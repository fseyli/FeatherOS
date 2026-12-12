//! Accounts, roles (admin/member/viewer), revocable sessions, TOTP 2FA,
//! recovery codes, WebAuthn passkeys, scoped API tokens, and CSRF Origin guard.

use std::{
    collections::HashMap,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::Context;
use argon2::{
    Argon2,
    password_hash::{
        PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
        rand_core::{OsRng, RngCore},
    },
};
use axum::{
    Json,
    body::Body,
    extract::{ConnectInfo, FromRequestParts, Path as AxumPath, State},
    http::{HeaderMap, Method, Request, StatusCode, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    db,
    error::{ApiResult, AppError},
    passkey,
    state::AppState,
    totp,
};

pub const SESSION_COOKIE: &str = "feather_session";
const MIN_PASSWORD_LEN: usize = 8;
const MAX_PASSWORD_LEN: usize = 256;
const API_TOKEN_PREFIX: &str = "fth_";

// ---------------------------------------------------------------------------
// CSRF / Origin protection middleware
// ---------------------------------------------------------------------------

/// Check whether an incoming HTTP request or WebSocket upgrade passes Origin CSRF validation.
pub fn check_origin(method: &Method, headers: &HeaderMap) -> Result<(), &'static str> {
    let is_ws = headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let state_changing = !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if !state_changing && !is_ws {
        return Ok(());
    }
    // Non-browser API clients using Bearer tokens without cookies are not vulnerable to CSRF.
    if headers.contains_key(header::AUTHORIZATION) && !headers.contains_key(header::COOKIE) {
        return Ok(());
    }
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return Ok(());
    };
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return Err("missing Host header");
    };
    let origin_authority = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .and_then(|rest| rest.split('/').next())
        .ok_or("invalid Origin header")?;

    if origin_authority.eq_ignore_ascii_case(host) {
        Ok(())
    } else {
        Err("cross-origin request rejected")
    }
}

pub async fn csrf_middleware(req: Request<Body>, next: Next) -> Response {
    if let Err(msg) = check_origin(req.method(), req.headers()) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": msg }))).into_response();
    }
    next.run(req).await
}

// ---------------------------------------------------------------------------
// Signing keys
// ---------------------------------------------------------------------------

pub struct Keys {
    encoding: EncodingKey,
    decoding: DecodingKey,
    aead_key: [u8; 32],
}

impl Keys {
    fn from_secret(secret: &[u8]) -> Self {
        let mut h = Sha256::new();
        h.update(b"feather-secrets-v1|");
        h.update(secret);
        let digest = h.finalize();
        let mut aead_key = [0u8; 32];
        aead_key.copy_from_slice(&digest[..32]);
        Self {
            encoding: EncodingKey::from_secret(secret),
            decoding: DecodingKey::from_secret(secret),
            aead_key,
        }
    }

    fn media_mac(&self, payload: &str) -> String {
        let mut h = Sha256::new();
        h.update(b"feather-media-links-v1|");
        h.update(self.aead_key);
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &h.finalize());
        hex::encode(ring::hmac::sign(&key, payload.as_bytes()).as_ref())
    }

    /// Short-lived, read-only link token for media players that cannot send
    /// headers. Bind each link to the session or device that requested it.
    pub fn media_token(&self, user: &AuthUser, version: i64, expires: i64) -> String {
        let issuer = match user.token_id {
            Some(id) => format!("t{id}"),
            None => format!("s{}", user.session_id.as_deref().unwrap_or_default()),
        };
        let payload = format!("{}.{version}.{expires}.{issuer}",user.id);
        format!("fmt_{payload}.{}", self.media_mac(&payload))
    }

    pub fn check_media_token<'a>(&self, token: &'a str, now: i64) -> Option<(i64, i64, &'a str)> {
        let rest = token.strip_prefix("fmt_")?;
        let (payload, mac) = rest.rsplit_once('.')?;
        let expected = self.media_mac(payload);
        if !bool::from(subtle::ConstantTimeEq::ct_eq(expected.as_bytes(), mac.as_bytes())) {
            return None;
        }
        let mut parts = payload.split('.');
        let user: i64 = parts.next()?.parse().ok()?;
        let version: i64 = parts.next()?.parse().ok()?;
        let expires: i64 = parts.next()?.parse().ok()?;
        let issuer = parts.next()?;
        (expires > now && parts.next().is_none()).then_some((user, version, issuer))
    }

    /// Encrypt a secret value at rest using AES-256-GCM (derived from `jwt.secret`).
    pub fn seal_secret(&self, plaintext: &str) -> Result<String, String> {
        use base64::{Engine, engine::general_purpose::STANDARD as B64};
        use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
        let unbound = UnboundKey::new(&aead::AES_256_GCM, &self.aead_key).map_err(|_| "invalid key")?;
        let key = LessSafeKey::new(unbound);
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let mut buf = plaintext.as_bytes().to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(b"feather-db-secret-v1"),
            &mut buf,
        )
        .map_err(|_| "encrypt failed")?;
        Ok(format!("enc:v1:{}:{}", B64.encode(nonce_bytes), B64.encode(buf)))
    }

    /// Decrypt a secret sealed by [`Self::seal_secret`], with backwards-compatible plaintext fallback.
    pub fn open_secret(&self, stored: &str) -> Option<String> {
        use base64::{Engine, engine::general_purpose::STANDARD as B64};
        use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
        let Some(rest) = stored.strip_prefix("enc:v1:") else {
            return Some(stored.to_owned());
        };
        let (nonce_b64, ct_b64) = rest.split_once(':')?;
        let nonce_vec = B64.decode(nonce_b64).ok()?;
        let nonce_arr: [u8; 12] = nonce_vec.try_into().ok()?;
        let mut ct = B64.decode(ct_b64).ok()?;
        let unbound = UnboundKey::new(&aead::AES_256_GCM, &self.aead_key).ok()?;
        let key = LessSafeKey::new(unbound);
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_arr),
                Aad::from(b"feather-db-secret-v1"),
                &mut ct,
            )
            .ok()?;
        String::from_utf8(plain.to_vec()).ok()
    }
}

pub fn load_or_create_keys(data_dir: &Path) -> anyhow::Result<Keys> {
    let path = data_dir.join("jwt.secret");
    match std::fs::read(&path) {
        Ok(bytes) if bytes.len() >= 32 => return Ok(Keys::from_secret(&bytes)),
        Ok(_) => anyhow::bail!("{} is too short; delete it to regenerate", path.display()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err).with_context(|| format!("cannot read {}", path.display())),
    }

    let mut secret = [0u8; 64];
    OsRng.fill_bytes(&mut secret);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    file.write_all(&secret)?;
    file.sync_all()?;
    tracing::info!(path = %path.display(), "generated new session signing secret");
    Ok(Keys::from_secret(&secret))
}

// ---------------------------------------------------------------------------
// Password hashing
// ---------------------------------------------------------------------------

pub async fn hash_password(password: String) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|err| anyhow::anyhow!("password hashing failed: {err}"))
    })
    .await?
}

pub async fn verify_password(password: String, hash: String) -> anyhow::Result<bool> {
    tokio::task::spawn_blocking(move || {
        let parsed =
            PasswordHash::new(&hash).map_err(|err| anyhow::anyhow!("corrupt password hash: {err}"))?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await?
}

fn dummy_hash() -> &'static str {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HASH.get_or_init(|| {
        let salt = SaltString::generate(&mut OsRng);
        let mut random = [0u8; 32];
        OsRng.fill_bytes(&mut random);
        Argon2::default()
            .hash_password(&random, &salt)
            .expect("argon2 with default params cannot fail")
            .to_string()
    })
}

fn random_hex(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    OsRng.fill_bytes(&mut buf);
    hex::encode(buf)
}

fn hash_api_token(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}

// ---------------------------------------------------------------------------
// Sessions & AuthUser extractor
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    uid: i64,
    ver: i64,
    #[serde(default)]
    sid: Option<String>,
    iat: i64,
    exp: i64,
}

async fn create_session(
    state: &AppState,
    uid: i64,
    version: i64,
    ip: Option<IpAddr>,
    headers: &HeaderMap,
) -> ApiResult<(String, String)> {
    let iat = db::now();
    let exp = iat + state.cfg.session_ttl_hours * 3600;
    let sid = random_hex(16);
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(180).collect::<String>());

    sqlx::query(
        "INSERT INTO user_sessions (id, user_id, created_at, last_seen_at, expires_at, ip, user_agent, revoked)
         VALUES (?, ?, ?, ?, ?, ?, ?, 0)",
    )
    .bind(&sid)
    .bind(uid)
    .bind(iat)
    .bind(iat)
    .bind(exp)
    .bind(ip.map(|i| i.to_string()))
    .bind(ua)
    .execute(&state.db)
    .await?;

    let claims = Claims {
        uid,
        ver: version,
        sid: Some(sid.clone()),
        iat,
        exp,
    };
    let token = encode(&Header::new(Algorithm::HS256), &claims, &state.keys.encoding)
        .map_err(|err| AppError::Internal(err.into()))?;
    Ok((token, sid))
}

fn session_cookie(state: &AppState, token: String) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .http_only(true)
        .secure(state.cfg.cookie_secure)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(time::Duration::hours(state.cfg.session_ttl_hours))
        .build()
}

fn removal_cookie() -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, "")).path("/").build()
}

fn token_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        && let Some(token) = value.strip_prefix("Bearer ")
    {
        return Some(token.trim().to_owned());
    }
    CookieJar::from_headers(headers)
        .get(SESSION_COOKIE)
        .map(|cookie| cookie.value().to_owned())
}

/// A `?mt=` media token on a GET under the media API (read-only).
async fn media_link_user(parts: &Parts, state: &AppState) -> Result<AuthUser, AppError> {
    // Nested routers see a shortened path; check the address as it arrived.
    let uri = parts.extensions.get::<axum::extract::OriginalUri>().map_or(&parts.uri, |o| &o.0);
    let path = uri.path();
    if parts.method != axum::http::Method::GET || !(path.starts_with("/api/v1/media/") || path.starts_with("/api/media/")) {
        return Err(AppError::Unauthorized);
    }
    let token = uri.query().unwrap_or_default().split('&').find_map(|kv| kv.strip_prefix("mt=")).ok_or(AppError::Unauthorized)?;
    let now = db::now();
    let (uid, version, issuer) = state.keys.check_media_token(token, now).ok_or(AppError::Unauthorized)?;
    let valid:bool = if let Some(tid)=issuer.strip_prefix('t') {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM api_tokens WHERE id=? AND user_id=? AND revoked=0
            AND (expires_at IS NULL OR expires_at>?) AND scopes!='lost')")
            .bind(tid).bind(uid).bind(now).fetch_one(&state.db).await?
    } else if let Some(sid)=issuer.strip_prefix('s') {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_sessions WHERE id=? AND user_id=? AND revoked=0 AND expires_at>?)")
            .bind(sid).bind(uid).bind(now).fetch_one(&state.db).await?
    } else { false };
    if !valid { return Err(AppError::Unauthorized); }
    let row: Option<(String, String, i64, i64)> =
        sqlx::query_as("SELECT username, role, session_version, totp_enabled FROM users WHERE id = ?").bind(uid).fetch_optional(&state.db).await?;
    // Changing the password (or signing out everywhere) invalidates media links too.
    let Some((username, role, _, totp)) = row.filter(|r| r.2 == version) else {
        return Err(AppError::Unauthorized);
    };
    Ok(AuthUser { id: uid, username, role, totp_enabled: totp != 0, session_id: None, token_scopes: Some(vec!["read".into()]), token_id: None })
}

/// The signed-in user (cookie/JWT session or scoped API token).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub role: String,
    #[serde(default)]
    pub totp_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Present when authenticated via a scoped API token (`fth_...`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_scopes: Option<Vec<String>>,
    /// The API token row used for this request (companion devices), if any.
    #[serde(skip)]
    pub token_id: Option<i64>,
}

impl AuthUser {
    /// Changing apps, storage, security, or system settings requires an administrator
    /// (and the `admin` scope when using a scoped API token).
    pub fn require_admin(&self) -> ApiResult<()> {
        if self.role != "admin" {
            return Err(AppError::Forbidden("administrator access required".into()));
        }
        if let Some(scopes) = &self.token_scopes
            && !scopes.iter().any(|s| s == "admin")
        {
            return Err(AppError::Forbidden("API token lacks `admin` scope".into()));
        }
        Ok(())
    }

    /// Non-viewer write check (used for member-accessible mutations).
    #[allow(dead_code)]
    pub fn require_scope(&self, scope: &str) -> ApiResult<()> {
        if self.role == "viewer" && scope != "read" {
            return Err(AppError::Forbidden("viewer accounts are read-only".into()));
        }
        if let Some(scopes) = &self.token_scopes
            && !scopes.iter().any(|s| s == scope || s == "admin")
        {
            return Err(AppError::Forbidden(format!("API token lacks `{scope}` scope")));
        }
        Ok(())
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let Some(token) = token_from_headers(&parts.headers) else {
            return media_link_user(parts, state).await;
        };

        // 1. Scoped API token (`fth_...`)
        if token.starts_with(API_TOKEN_PREFIX) {
            type ApiTokenRow = (i64, i64, String, Option<i64>, String, String, i64);
            let hash = hash_api_token(&token);
            let now = db::now();
            let row: Option<ApiTokenRow> = sqlx::query_as(
                "SELECT t.id, t.user_id, t.scopes, t.expires_at, u.username, u.role, u.totp_enabled
                 FROM api_tokens t JOIN users u ON u.id = t.user_id
                 WHERE t.token_hash = ? AND t.revoked = 0",
            )
            .bind(&hash)
            .fetch_optional(&state.db)
            .await?;

            let Some((tid, uid, scopes_str, exp, username, role, totp_enabled)) = row else {
                return Err(AppError::Unauthorized);
            };
            if exp.is_some_and(|e| e <= now) {
                return Err(AppError::Unauthorized);
            }
            let _ = sqlx::query("UPDATE api_tokens SET last_used_at = ? WHERE id = ?")
                .bind(now)
                .bind(tid)
                .execute(&state.db)
                .await;

            let scopes: Vec<String> = scopes_str
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
            // A phone marked lost may only learn that it's lost and confirm it wiped itself.
            let uri = parts.extensions.get::<axum::extract::OriginalUri>().map_or(&parts.uri, |o| &o.0);
            let path = uri.path().strip_prefix("/api/v1").or_else(||uri.path().strip_prefix("/api")).unwrap_or(uri.path());
            if scopes.iter().any(|s| s == "lost") && !matches!(path,"/device/status" | "/device/wiped") {
                return Err(AppError::Unauthorized);
            }
            if path.starts_with("/auth/") && !matches!(path,"/auth/status" | "/auth/me" | "/auth/profile" | "/auth/logout")
                && !scopes.iter().any(|s|s=="admin") {
                return Err(AppError::Forbidden("Account management requires a signed-in session".into()));
            }
            return Ok(Self {
                id: uid,
                username,
                role,
                totp_enabled: totp_enabled != 0,
                session_id: None,
                token_scopes: Some(scopes),
                token_id: Some(tid),
            });
        }

        // 2. Signed JWT session
        let data = decode::<Claims>(&token, &state.keys.decoding, &Validation::new(Algorithm::HS256))
            .map_err(|_| AppError::Unauthorized)?;

        let row: Option<(String, String, i64, i64)> =
            sqlx::query_as("SELECT username, role, session_version, totp_enabled FROM users WHERE id = ?")
                .bind(data.claims.uid)
                .fetch_optional(&state.db)
                .await?;

        let Some((username, role, _version, totp_enabled)) = row.filter(|r| r.2 == data.claims.ver) else {
            return Err(AppError::Unauthorized);
        };

        if let Some(ref sid) = data.claims.sid {
            let sess: Option<(i64, i64)> =
                sqlx::query_as("SELECT revoked, expires_at FROM user_sessions WHERE id = ? AND user_id = ?")
                    .bind(sid)
                    .bind(data.claims.uid)
                    .fetch_optional(&state.db)
                    .await?;
            let now = db::now();
            match sess {
                Some((0, exp)) if exp > now => {
                    let _ = sqlx::query("UPDATE user_sessions SET last_seen_at = ? WHERE id = ?")
                        .bind(now)
                        .bind(sid)
                        .execute(&state.db)
                        .await;
                }
                _ => return Err(AppError::Unauthorized),
            }
        }

        Ok(Self {
            id: data.claims.uid,
            username,
            role,
            totp_enabled: totp_enabled != 0,
            session_id: data.claims.sid,
            token_scopes: None,
            token_id: None,
        })
    }
}

// ---------------------------------------------------------------------------
// Brute-force protection
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct LoginGuard {
    entries: Mutex<HashMap<IpAddr, Attempts>>,
}

struct Attempts {
    failures: u32,
    last_failure: Instant,
    locked_until: Option<Instant>,
}

impl LoginGuard {
    const FREE_ATTEMPTS: u32 = 5;
    const FORGET_AFTER: Duration = Duration::from_secs(15 * 60);

    fn check(&self, ip: IpAddr) -> Result<(), u64> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        entries.retain(|_, a| now.duration_since(a.last_failure) < Self::FORGET_AFTER);
        match entries.get(&ip).and_then(|a| a.locked_until) {
            Some(until) if until > now => Err((until - now).as_secs().max(1)),
            _ => Ok(()),
        }
    }

    fn record_failure(&self, ip: IpAddr) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let entry = entries.entry(ip).or_insert(Attempts {
            failures: 0,
            last_failure: now,
            locked_until: None,
        });
        entry.failures += 1;
        entry.last_failure = now;
        if entry.failures >= Self::FREE_ATTEMPTS {
            let exponent = (entry.failures - Self::FREE_ATTEMPTS).min(4);
            let minutes = (1u64 << exponent).min(15);
            entry.locked_until = Some(now + Duration::from_secs(minutes * 60));
        }
    }

    fn clear(&self, ip: IpAddr) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&ip);
    }
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

fn validate_username(username: &str) -> ApiResult<()> {
    let ok = (2..=32).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && username.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(AppError::BadRequest(
            "username must be 2–32 characters: letters, digits, '.', '-' or '_'".into(),
        ))
    }
}

fn validate_password(password: &str) -> ApiResult<()> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN {
        return Err(AppError::BadRequest(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    if len > MAX_PASSWORD_LEN {
        return Err(AppError::BadRequest("password is too long".into()));
    }
    Ok(())
}

fn validate_role(role: &str) -> ApiResult<()> {
    if matches!(role, "admin" | "member" | "viewer") {
        Ok(())
    } else {
        Err(AppError::BadRequest("role must be admin, member or viewer".into()))
    }
}

// ---------------------------------------------------------------------------
// Core auth handlers
// ---------------------------------------------------------------------------

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    setup_required: bool,
    user: Option<AuthUser>,
    passkeys_available: bool,
}

#[utoipa::path(get, path = "/api/v1/auth/status", tag = "auth",
    responses((status = 200, body = StatusResponse), (status = 401, description = "Unauthenticated"), (status = 429, description = "Rate limited")))]
pub async fn status(State(state): State<AppState>, mut parts: Parts) -> ApiResult<Json<StatusResponse>> {
    let (users,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(&state.db)
        .await?;
    let (pk_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM passkeys")
        .fetch_one(&state.db)
        .await
        .unwrap_or((0,));
    let user = AuthUser::from_request_parts(&mut parts, &state).await.ok();
    Ok(Json(StatusResponse {
        setup_required: users == 0,
        user,
        passkeys_available: pk_count > 0,
    }))
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    username: String,
    password: String,
    #[serde(default)]
    totp_code: Option<String>,
    #[serde(default)]
    recovery_code: Option<String>,
    /// An approved "Approve on your phone" request: id and the browser's nonce.
    #[serde(default)]
    approval_id: Option<i64>,
    #[serde(default)]
    approval_nonce: Option<String>,
}

#[utoipa::path(post, path = "/api/v1/auth/setup", tag = "auth", request_body = Credentials,
    responses((status = 200, body = AuthUser), (status = 401, description = "Unauthenticated"), (status = 429, description = "Rate limited")))]
pub async fn setup(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<Credentials>,
) -> ApiResult<(CookieJar, Json<AuthUser>)> {
    let username = body.username.trim().to_owned();
    validate_username(&username)?;
    validate_password(&body.password)?;

    let hash = hash_password(body.password).await?;
    let now = db::now();
    let result = sqlx::query(
        "INSERT INTO users (username, password_hash, role, created_at, last_login_at)
         SELECT ?, ?, 'admin', ?, ? WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .bind(&username)
    .bind(&hash)
    .bind(now)
    .bind(now)
    .execute(&state.db)
    .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::Conflict("setup has already been completed".into()));
    }
    let id = result.last_insert_rowid();
    db::audit(&state.db, Some(&username), "auth.setup", None, Some(addr.ip())).await;
    tracing::info!(%username, "administrator account created");

    let (token, sid) = create_session(&state, id, 1, Some(addr.ip()), &headers).await?;
    Ok((
        jar.add(session_cookie(&state, token)),
        Json(AuthUser {
            id,
            username,
            role: "admin".into(),
            totp_enabled: false,
            session_id: Some(sid),
            token_scopes: None,
            token_id: None,
        }),
    ))
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(untagged)]
pub enum LoginResult {
    MfaChallenge {
        #[serde(rename = "mfaRequired")]
        mfa_required: bool,
    },
    /// Waiting for the user's phone; a 2FA code still works when `mfaAvailable`.
    PhoneApproval {
        #[serde(rename = "approvalRequired")]
        approval_required: bool,
        approval: serde_json::Value,
        #[serde(rename = "mfaAvailable")]
        mfa_available: bool,
    },
    Authenticated(AuthUser),
}

#[utoipa::path(post, path = "/api/v1/auth/login", tag = "auth", request_body = Credentials,
    responses((status = 200, body = LoginResult), (status = 401, description = "Unauthenticated"), (status = 429, description = "Rate limited")))]
pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<Credentials>,
) -> ApiResult<(CookieJar, Json<LoginResult>)> {
    let ip = addr.ip();
    state.login_guard.check(ip).map_err(AppError::TooManyRequests)?;

    type LoginRow = (i64, String, String, String, i64, Option<String>, i64);
    let username = body.username.trim();
    let row: Option<LoginRow> = sqlx::query_as(
        "SELECT id, username, password_hash, role, session_version, totp_secret, totp_enabled
         FROM users WHERE username = ?",
    )
    .bind(username)
    .fetch_optional(&state.db)
    .await?;

    let hash = row
        .as_ref()
        .map(|r| r.2.clone())
        .unwrap_or_else(|| dummy_hash().to_owned());
    let password_ok = verify_password(body.password, hash).await?;

    let Some((id, username, _, role, version, totp_secret, totp_enabled)) = row.filter(|_| password_ok) else {
        state.login_guard.record_failure(ip);
        db::audit(&state.db, Some(username), "auth.login_failed", None, Some(ip)).await;
        return Err(AppError::BadRequest("incorrect username or password".into()));
    };

    let phone = crate::api::approvals::login_needs_phone(&state, id).await?;
    let phone_ok = match (body.approval_id, body.approval_nonce.as_deref()) {
        (Some(aid), Some(nonce)) => crate::api::approvals::consume(&state, id, aid, nonce, "login", None).await?,
        _ => false,
    };
    if (totp_enabled != 0 || phone) && !phone_ok {
        let supplied_totp = body.totp_code.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let supplied_rec = body.recovery_code.as_deref().map(str::trim).filter(|s| !s.is_empty());

        if supplied_totp.is_none() && supplied_rec.is_none() {
            if phone {
                let agent = headers.get("user-agent").and_then(|v| v.to_str().ok()).map(str::to_string);
                let approval = crate::api::approvals::create(&state, id, "login", "Sign in to the web dashboard", Some(ip.to_string()), agent).await?;
                db::audit(&state.db, Some(&username), "auth.phone_approval_requested", None, Some(ip)).await;
                return Ok((jar, Json(LoginResult::PhoneApproval { approval_required: true, approval, mfa_available: totp_enabled != 0 })));
            }
            return Ok((jar, Json(LoginResult::MfaChallenge { mfa_required: true })));
        }

        let mfa_ok = if let Some(code) = supplied_totp.filter(|_| totp_enabled != 0) {
            totp_secret
                .as_deref()
                .is_some_and(|s| totp::verify_code(s, code, db::now() as u64))
        } else if let Some(rec) = supplied_rec {
            consume_recovery_code(&state.db, id, rec).await?
        } else {
            false
        };

        if !mfa_ok {
            state.login_guard.record_failure(ip);
            db::audit(&state.db, Some(&username), "auth.mfa_failed", None, Some(ip)).await;
            return Err(AppError::BadRequest("invalid verification or recovery code".into()));
        }
    }

    state.login_guard.clear(ip);
    sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
        .bind(db::now())
        .bind(id)
        .execute(&state.db)
        .await?;
    db::audit(&state.db, Some(&username), "auth.login", None, Some(ip)).await;

    let (token, sid) = create_session(&state, id, version, Some(ip), &headers).await?;
    Ok((
        jar.add(session_cookie(&state, token)),
        Json(LoginResult::Authenticated(AuthUser {
            id,
            username,
            role,
            totp_enabled: totp_enabled != 0,
            session_id: Some(sid),
            token_scopes: None,
            token_id: None,
        })),
    ))
}

async fn consume_recovery_code(db: &sqlx::SqlitePool, user_id: i64, raw: &str) -> ApiResult<bool> {
    let hash = totp::hash_recovery_code(user_id, raw);
    let res = sqlx::query(
        "UPDATE recovery_codes SET used_at = ? WHERE user_id = ? AND code_hash = ? AND used_at IS NULL",
    )
    .bind(db::now())
    .bind(user_id)
    .bind(&hash)
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn logout(State(state): State<AppState>, mut parts: Parts, jar: CookieJar) -> CookieJar {
    if let Ok(user) = AuthUser::from_request_parts(&mut parts, &state).await
        && let Some(sid) = user.session_id
    {
        let _ = sqlx::query("UPDATE user_sessions SET revoked = 1 WHERE id = ?")
            .bind(&sid)
            .execute(&state.db)
            .await;
    }
    jar.remove(removal_cookie())
}

#[utoipa::path(get, path = "/api/v1/auth/me", tag = "auth",
    responses((status = 200, body = AuthUser), (status = 401, description = "Unauthenticated"), (status = 429, description = "Rate limited")))]
pub async fn me(user: AuthUser) -> Json<AuthUser> {
    Json(user)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePassword {
    current_password: String,
    new_password: String,
}

pub async fn change_password(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    user: AuthUser,
    jar: CookieJar,
    Json(body): Json<ChangePassword>,
) -> ApiResult<(CookieJar, Json<AuthUser>)> {
    validate_password(&body.new_password)?;
    if body.new_password == body.current_password {
        return Err(AppError::BadRequest(
            "the new password must differ from the current one".into(),
        ));
    }

    let (hash,): (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    if !verify_password(body.current_password, hash).await? {
        return Err(AppError::BadRequest("current password is incorrect".into()));
    }

    let new_hash = hash_password(body.new_password).await?;
    let (version,): (i64,) = sqlx::query_as(
        "UPDATE users SET password_hash = ?, session_version = session_version + 1
         WHERE id = ? RETURNING session_version",
    )
    .bind(&new_hash)
    .bind(user.id)
    .fetch_one(&state.db)
    .await?;
    let _ = sqlx::query("UPDATE user_sessions SET revoked = 1 WHERE user_id = ?")
        .bind(user.id)
        .execute(&state.db)
        .await;
    db::audit(&state.db, Some(&user.username), "auth.password_changed", None, Some(addr.ip())).await;

    let (token, sid) = create_session(&state, user.id, version, Some(addr.ip()), &headers).await?;
    let mut updated = user;
    updated.session_id = Some(sid);
    Ok((jar.add(session_cookie(&state, token)), Json(updated)))
}

// ---------------------------------------------------------------------------
// TOTP 2FA & Recovery codes
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpSetupResponse {
    secret: String,
    otpauth_uri: String,
}

pub async fn totp_setup(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<TotpSetupResponse>> {
    let secret = totp::generate_secret();
    sqlx::query("UPDATE users SET totp_secret = ?, totp_enabled = 0 WHERE id = ?")
        .bind(&secret)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    let uri = totp::otpauth_uri(&user.username, &secret);
    Ok(Json(TotpSetupResponse { secret, otpauth_uri: uri }))
}

#[derive(Deserialize)]
pub struct TotpCodeBody {
    code: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpEnableResponse {
    enabled: bool,
    recovery_codes: Vec<String>,
}

pub async fn totp_enable(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<TotpCodeBody>,
) -> ApiResult<Json<TotpEnableResponse>> {
    let (secret,): (Option<String>,) = sqlx::query_as("SELECT totp_secret FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    let secret = secret.ok_or_else(|| AppError::BadRequest("start TOTP setup first".into()))?;
    if !totp::verify_code(&secret, &body.code, db::now() as u64) {
        return Err(AppError::BadRequest("verification code did not match".into()));
    }

    sqlx::query("UPDATE users SET totp_enabled = 1 WHERE id = ?")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?")
        .bind(user.id)
        .execute(&state.db)
        .await?;

    let codes = totp::generate_recovery_codes();
    for c in &codes {
        let hash = totp::hash_recovery_code(user.id, c);
        sqlx::query("INSERT INTO recovery_codes (user_id, code_hash) VALUES (?, ?)")
            .bind(user.id)
            .bind(&hash)
            .execute(&state.db)
            .await?;
    }
    db::audit(&state.db, Some(&user.username), "auth.totp_enabled", None, Some(addr.ip())).await;
    Ok(Json(TotpEnableResponse { enabled: true, recovery_codes: codes }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpDisableBody {
    password: String,
    code: String,
}

pub async fn totp_disable(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    headers: HeaderMap,
    Json(body): Json<TotpDisableBody>,
) -> ApiResult<Json<serde_json::Value>> {
    crate::api::approvals::guard(&state, &user, &headers, "Turn off two-factor sign-in").await?;
    let (hash, secret): (String, Option<String>) =
        sqlx::query_as("SELECT password_hash, totp_secret FROM users WHERE id = ?")
            .bind(user.id)
            .fetch_one(&state.db)
            .await?;
    if !verify_password(body.password, hash).await? {
        return Err(AppError::BadRequest("password is incorrect".into()));
    }
    let ok = secret
        .as_deref()
        .is_some_and(|s| totp::verify_code(s, &body.code, db::now() as u64))
        || consume_recovery_code(&state.db, user.id, &body.code).await?;
    if !ok {
        return Err(AppError::BadRequest("invalid TOTP or recovery code".into()));
    }

    sqlx::query("UPDATE users SET totp_enabled = 0, totp_secret = NULL WHERE id = ?")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "auth.totp_disabled", None, Some(addr.ip())).await;
    Ok(Json(serde_json::json!({ "enabled": false })))
}

// ---------------------------------------------------------------------------
// Sessions list & revoke
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub current: bool,
}

pub async fn list_sessions(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<SessionInfo>>> {
    type SessionRow = (String, i64, i64, i64, Option<String>, Option<String>);
    let rows: Vec<SessionRow> = sqlx::query_as(
        "SELECT id, created_at, last_seen_at, expires_at, ip, user_agent
         FROM user_sessions WHERE user_id = ? AND revoked = 0 AND expires_at > ?
         ORDER BY last_seen_at DESC",
    )
    .bind(user.id)
    .bind(db::now())
    .fetch_all(&state.db)
    .await?;

    let list = rows
        .into_iter()
        .map(|(id, created_at, last_seen_at, expires_at, ip, user_agent)| {
            let current = user.session_id.as_deref() == Some(id.as_str());
            SessionInfo { id, created_at, last_seen_at, expires_at, ip, user_agent, current }
        })
        .collect();
    Ok(Json(list))
}

pub async fn revoke_session(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    AxumPath(sid): AxumPath<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let res = sqlx::query("UPDATE user_sessions SET revoked = 1 WHERE id = ? AND user_id = ?")
        .bind(&sid)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "auth.session_revoked", Some(&sid), Some(addr.ip())).await;
    Ok(Json(serde_json::json!({ "revoked": true })))
}

// ---------------------------------------------------------------------------
// Scoped API tokens
// ---------------------------------------------------------------------------

const VALID_SCOPES: [&str; 6] = ["read", "apps", "storage", "files", "network", "admin"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiTokenInfo {
    pub id: i64,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<String>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub expires_at: Option<i64>,
}

pub async fn list_tokens(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<ApiTokenInfo>>> {
    type TokenListRow = (i64, String, String, String, i64, Option<i64>, Option<i64>);
    let rows: Vec<TokenListRow> = sqlx::query_as(
        "SELECT id, name, prefix, scopes, created_at, last_used_at, expires_at
         FROM api_tokens WHERE user_id = ? AND revoked = 0 ORDER BY created_at DESC",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(
        rows.into_iter()
            .map(|(id, name, prefix, scopes, created_at, last_used_at, expires_at)| ApiTokenInfo {
                id,
                name,
                prefix,
                scopes: scopes.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect(),
                created_at,
                last_used_at,
                expires_at,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTokenBody {
    name: String,
    scopes: Vec<String>,
    expires_days: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTokenResponse {
    id: i64,
    name: String,
    prefix: String,
    token: String,
    scopes: Vec<String>,
}

pub async fn create_token(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CreateTokenBody>,
) -> ApiResult<Json<CreateTokenResponse>> {
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("token name must be 1–64 characters".into()));
    }
    if body.scopes.is_empty() {
        return Err(AppError::BadRequest("select at least one token scope".into()));
    }
    for s in &body.scopes {
        if !VALID_SCOPES.contains(&s.as_str()) {
            return Err(AppError::BadRequest(format!("unknown scope `{s}`")));
        }
        if s == "admin" && user.role != "admin" {
            return Err(AppError::Forbidden("only administrators can mint `admin`-scoped tokens".into()));
        }
        if s != "read" && user.role == "viewer" {
            return Err(AppError::Forbidden("viewer accounts can only create `read`-scoped tokens".into()));
        }
    }

    let prefix = format!("{API_TOKEN_PREFIX}{}", random_hex(4));
    let secret = random_hex(24);
    let full_token = format!("{prefix}_{secret}");
    let hash = hash_api_token(&full_token);
    let now = db::now();
    let expires_at = body.expires_days.filter(|&d| d > 0).map(|d| now + d * 86_400);
    let scopes_csv = body.scopes.join(",");

    let res = sqlx::query(
        "INSERT INTO api_tokens (user_id, name, prefix, token_hash, scopes, created_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(user.id)
    .bind(&name)
    .bind(&prefix)
    .bind(&hash)
    .bind(&scopes_csv)
    .bind(now)
    .bind(expires_at)
    .execute(&state.db)
    .await?;

    let id = res.last_insert_rowid();
    db::audit(&state.db, Some(&user.username), "auth.token_created", Some(&name), Some(addr.ip())).await;
    Ok(Json(CreateTokenResponse {
        id,
        name,
        prefix,
        token: full_token,
        scopes: body.scopes,
    }))
}

pub async fn revoke_token(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let res = sqlx::query("UPDATE api_tokens SET revoked = 1 WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "auth.token_revoked", Some(&id.to_string()), Some(addr.ip())).await;
    Ok(Json(serde_json::json!({ "revoked": true })))
}

// ---------------------------------------------------------------------------
// WebAuthn / Passkeys
// ---------------------------------------------------------------------------

fn rp_id_from_headers(headers: &HeaderMap) -> String {
    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|h| {
            if h.starts_with('[') {
                h.split(']').next().unwrap_or("localhost").trim_start_matches('[').to_owned()
            } else {
                h.split(':').next().unwrap_or("localhost").to_owned()
            }
        })
        .unwrap_or_else(|| "localhost".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyInfo {
    id: String,
    name: String,
    created_at: i64,
    last_used_at: Option<i64>,
}

pub async fn list_passkeys(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<PasskeyInfo>>> {
    let rows: Vec<(String, String, i64, Option<i64>)> = sqlx::query_as(
        "SELECT id, name, created_at, last_used_at FROM passkeys WHERE user_id = ? ORDER BY created_at DESC",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, created_at, last_used_at)| PasskeyInfo { id, name, created_at, last_used_at })
            .collect(),
    ))
}

pub async fn passkey_register_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: AuthUser,
) -> ApiResult<Json<serde_json::Value>> {
    let rp_id = rp_id_from_headers(&headers);
    let challenge = state.passkeys.issue(Some(user.id), rp_id.clone());
    Ok(Json(serde_json::json!({
        "challenge": challenge,
        "rp": { "id": rp_id, "name": "Feather OS" },
        "user": { "id": format!("feather-{}", user.id), "name": user.username, "displayName": user.username },
        "pubKeyCredParams": [{ "type": "public-key", "alg": -7 }]
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRegisterFinish {
    name: String,
    credential_id: String,
    public_key_spki: String,
    client_data_json: String,
}

pub async fn passkey_register_finish(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<PasskeyRegisterFinish>,
) -> ApiResult<Json<PasskeyInfo>> {
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("passkey name must be 1–64 characters".into()));
    }
    // Decode clientDataJSON to extract challenge and verify pending ceremony
    let raw_cd = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &body.client_data_json)
        .map_err(|_| AppError::BadRequest("invalid clientDataJSON".into()))?;
    let cd: passkey::ClientData =
        serde_json::from_slice(&raw_cd).map_err(|_| AppError::BadRequest("malformed clientDataJSON".into()))?;
    let pending = state
        .passkeys
        .take(&cd.challenge)
        .filter(|p| p.user_id == Some(user.id))
        .ok_or_else(|| AppError::BadRequest("passkey registration challenge expired or invalid".into()))?;
    passkey::parse_client_data(&body.client_data_json, "webauthn.create", &pending.rp_id)
        .map_err(AppError::BadRequest)?;

    let spki = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &body.public_key_spki)
        .map_err(|_| AppError::BadRequest("invalid public key encoding".into()))?;
    passkey::extract_p256_point_from_spki(&spki).map_err(AppError::BadRequest)?;

    let id = random_hex(12);
    let now = db::now();
    sqlx::query(
        "INSERT INTO passkeys (id, user_id, name, credential_id, public_key_spki, sign_count, created_at)
         VALUES (?, ?, ?, ?, ?, 0, ?)",
    )
    .bind(&id)
    .bind(user.id)
    .bind(&name)
    .bind(&body.credential_id)
    .bind(&body.public_key_spki)
    .bind(now)
    .execute(&state.db)
    .await?;

    db::audit(&state.db, Some(&user.username), "auth.passkey_added", Some(&name), Some(addr.ip())).await;
    Ok(Json(PasskeyInfo { id, name, created_at: now, last_used_at: None }))
}

pub async fn delete_passkey(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let res = sqlx::query("DELETE FROM passkeys WHERE id = ? AND user_id = ?")
        .bind(&id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "auth.passkey_removed", Some(&id), Some(addr.ip())).await;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn passkey_login_start(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<serde_json::Value>> {
    let rp_id = rp_id_from_headers(&headers);
    let challenge = state.passkeys.issue(None, rp_id.clone());
    let creds: Vec<(String,)> = sqlx::query_as("SELECT credential_id FROM passkeys")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(serde_json::json!({
        "challenge": challenge,
        "rpId": rp_id,
        "allowCredentials": creds.into_iter().map(|(id,)| serde_json::json!({ "type": "public-key", "id": id })).collect::<Vec<_>>()
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyLoginFinish {
    credential_id: String,
    authenticator_data: String,
    client_data_json: String,
    signature: String,
}

pub async fn passkey_login_finish(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<PasskeyLoginFinish>,
) -> ApiResult<(CookieJar, Json<AuthUser>)> {
    state.login_guard.check(addr.ip()).map_err(AppError::TooManyRequests)?;

    let raw_cd = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &body.client_data_json)
        .map_err(|_| AppError::BadRequest("invalid clientDataJSON".into()))?;
    let cd: passkey::ClientData =
        serde_json::from_slice(&raw_cd).map_err(|_| AppError::BadRequest("malformed clientDataJSON".into()))?;
    let pending = state
        .passkeys
        .take(&cd.challenge)
        .ok_or_else(|| AppError::BadRequest("passkey login challenge expired".into()))?;
    let (raw, _) = passkey::parse_client_data(&body.client_data_json, "webauthn.get", &pending.rp_id)
        .map_err(AppError::BadRequest)?;

    type PasskeyLoginRow = (String, i64, String, i64, String, String, i64, i64);
    let row: Option<PasskeyLoginRow> = sqlx::query_as(
        "SELECT p.id, p.user_id, p.public_key_spki, p.sign_count, u.username, u.role, u.session_version, u.totp_enabled
         FROM passkeys p JOIN users u ON u.id = p.user_id WHERE p.credential_id = ?",
    )
    .bind(&body.credential_id)
    .fetch_optional(&state.db)
    .await?;

    let Some((pk_id, uid, spki, prev_count, username, role, version, totp_enabled)) = row else {
        state.login_guard.record_failure(addr.ip());
        return Err(AppError::BadRequest("unknown passkey".into()));
    };

    let new_count = passkey::verify_assertion(
        &spki,
        &body.authenticator_data,
        &raw,
        &body.signature,
        &pending.rp_id,
        prev_count as u32,
    )
    .map_err(|e| {
        state.login_guard.record_failure(addr.ip());
        AppError::BadRequest(e)
    })?;

    let now = db::now();
    let _ = sqlx::query("UPDATE passkeys SET sign_count = ?, last_used_at = ? WHERE id = ?")
        .bind(new_count as i64)
        .bind(now)
        .bind(&pk_id)
        .execute(&state.db)
        .await;
    let _ = sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
        .bind(now)
        .bind(uid)
        .execute(&state.db)
        .await;

    state.login_guard.clear(addr.ip());
    db::audit(&state.db, Some(&username), "auth.passkey_login", None, Some(addr.ip())).await;
    let (token, sid) = create_session(&state, uid, version, Some(addr.ip()), &headers).await?;
    Ok((
        jar.add(session_cookie(&state, token)),
        Json(AuthUser {
            id: uid,
            username,
            role,
            totp_enabled: totp_enabled != 0,
            session_id: Some(sid),
            token_scopes: None,
            token_id: None,
        }),
    ))
}

// ---------------------------------------------------------------------------
// User management (RBAC — admin only)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserRecord {
    pub id: i64,
    pub username: String,
    pub display_name: Option<String>,
    pub role: String,
    pub totp_enabled: bool,
    pub created_at: i64,
    pub last_login_at: Option<i64>,
}

pub async fn list_users(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<UserRecord>>> {
    user.require_admin()?;
    type UserRow = (i64, String, Option<String>, String, i64, i64, Option<i64>);
    let rows: Vec<UserRow> = sqlx::query_as(
        "SELECT id, username, display_name, role, totp_enabled, created_at, last_login_at
         FROM users ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;

    Ok(Json(
        rows.into_iter()
            .map(|(id, username, display_name, role, totp_enabled, created_at, last_login_at)| UserRecord {
                id,
                username,
                display_name,
                role,
                totp_enabled: totp_enabled != 0,
                created_at,
                last_login_at,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserBody {
    username: String,
    display_name: Option<String>,
    password: String,
    role: String,
}

pub async fn create_user(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    admin: AuthUser,
    Json(body): Json<CreateUserBody>,
) -> ApiResult<Json<UserRecord>> {
    admin.require_admin()?;
    let username = body.username.trim().to_owned();
    validate_username(&username)?;
    validate_password(&body.password)?;
    validate_role(&body.role)?;

    let hash = hash_password(body.password).await?;
    let now = db::now();
    let res = sqlx::query(
        "INSERT INTO users (username, display_name, password_hash, role, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&username)
    .bind(body.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(&hash)
    .bind(&body.role)
    .bind(now)
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("user `{username}` already exists")))?;

    let id = res.last_insert_rowid();
    db::audit(
        &state.db,
        Some(&admin.username),
        "users.created",
        Some(&format!("{username} ({})", body.role)),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(UserRecord {
        id,
        username,
        display_name: body.display_name,
        role: body.role,
        totp_enabled: false,
        created_at: now,
        last_login_at: None,
    }))
}

#[derive(Deserialize)]
pub struct UpdateUserRoleBody {
    role: String,
}

pub async fn update_user_role(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    admin: AuthUser,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<UpdateUserRoleBody>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require_admin()?;
    validate_role(&body.role)?;
    if id == admin.id && body.role != "admin" {
        return Err(AppError::BadRequest("you cannot remove your own administrator role".into()));
    }
    let res = sqlx::query("UPDATE users SET role = ? WHERE id = ?")
        .bind(&body.role)
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.db,
        Some(&admin.username),
        "users.role_updated",
        Some(&format!("id={id} role={}", body.role)),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn delete_user(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    admin: AuthUser,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require_admin()?;
    if id == admin.id {
        return Err(AppError::BadRequest("you cannot delete your own account".into()));
    }
    let res = sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&admin.username), "users.deleted", Some(&id.to_string()), Some(addr.ip())).await;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        assert!(validate_username("alex").is_ok());
        assert!(validate_username("alex.m-2").is_ok());
        assert!(validate_username("a").is_err());
        assert!(validate_username(".alex").is_err());
        assert!(validate_username("alex smith").is_err());
    }

    #[test]
    fn passwords() {
        assert!(validate_password("short").is_err());
        assert!(validate_password("long enough").is_ok());
    }

    #[tokio::test]
    async fn hash_roundtrip() {
        let hash = hash_password("correct horse".into()).await.unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse".into(), hash.clone()).await.unwrap());
        assert!(!verify_password("wrong horse".into(), hash).await.unwrap());
    }

    #[test]
    fn lockout_after_repeated_failures() {
        let guard = LoginGuard::default();
        let ip: IpAddr = "10.0.0.5".parse().unwrap();
        for _ in 0..4 {
            guard.record_failure(ip);
            assert!(guard.check(ip).is_ok());
        }
        guard.record_failure(ip);
        assert!(guard.check(ip).is_err());
        guard.clear(ip);
        assert!(guard.check(ip).is_ok());
    }

    #[test]
    fn csrf_rejects_cross_origin_mutations_and_ws() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "feather.local:8080".parse().unwrap());
        h.insert(header::ORIGIN, "http://feather.local:8080".parse().unwrap());
        assert!(check_origin(&Method::POST, &h).is_ok());

        // Cross-origin POST rejected
        h.insert(header::ORIGIN, "https://evil.example".parse().unwrap());
        assert!(check_origin(&Method::POST, &h).is_err());

        // Cross-origin WebSocket upgrade rejected
        h.insert(header::UPGRADE, "websocket".parse().unwrap());
        assert!(check_origin(&Method::GET, &h).is_err());

        // Pure Bearer API token without cookie allowed
        let mut api_h = HeaderMap::new();
        api_h.insert(header::HOST, "feather.local:8080".parse().unwrap());
        api_h.insert(header::ORIGIN, "https://client.example".parse().unwrap());
        api_h.insert(header::AUTHORIZATION, "Bearer fth_1234_abcd".parse().unwrap());
        assert!(check_origin(&Method::POST, &api_h).is_ok());
    }

    #[test]
    fn rbac_and_token_scopes_enforce_least_privilege() {
        let member = AuthUser {
            id: 2,
            username: "sam".into(),
            role: "member".into(),
            totp_enabled: false,
            session_id: None,
            token_scopes: None,
            token_id: None,
        };
        assert!(member.require_admin().is_err());
        assert!(member.require_scope("files").is_ok());

        let viewer = AuthUser {
            id: 3,
            username: "guest".into(),
            role: "viewer".into(),
            totp_enabled: false,
            session_id: None,
            token_scopes: None,
            token_id: None,
        };
        assert!(viewer.require_admin().is_err());
        assert!(viewer.require_scope("files").is_err());
        assert!(viewer.require_scope("read").is_ok());

        let scoped_admin = AuthUser {
            id: 1,
            username: "alex".into(),
            role: "admin".into(),
            totp_enabled: true,
            session_id: None,
            token_scopes: Some(vec!["read".into(), "apps".into()]),
            token_id: None,
        };
        // Even an admin user's token cannot perform admin actions without the `admin` scope
        assert!(scoped_admin.require_admin().is_err());
        assert!(scoped_admin.require_scope("apps").is_ok());
        assert!(scoped_admin.require_scope("storage").is_err());
    }

    #[test]
    fn keys_seal_and_open_secrets_at_rest() {
        let keys = Keys::from_secret(b"0123456789abcdef0123456789abcdef");
        let sealed = keys.seal_secret("tk_super_secret").unwrap();
        assert!(sealed.starts_with("enc:v1:"));
        assert!(!sealed.contains("tk_super_secret"));
        assert_eq!(keys.open_secret(&sealed).as_deref(), Some("tk_super_secret"));
        // Plaintext fallback for legacy rows
        assert_eq!(keys.open_secret("legacy-plain").as_deref(), Some("legacy-plain"));
    }
}
