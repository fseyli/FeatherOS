//! Approve on your phone.
//!
//! A sign-in to the web dashboard, or an admin action, can wait for a tap on
//! the user's paired phone instead of a typed 2FA code. The computer shows a
//! two-digit number; the phone shows three numbers and the user picks the one
//! on the computer (number matching stops "approve by accident"). TOTP and
//! recovery codes keep working, so a lost phone never locks anyone out.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::HeaderMap,
};
use rand_core::{OsRng, RngCore};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    totp,
};

use super::security::{setting_get, setting_set};

/// How long a request waits for the phone.
const TTL_SECS: i64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    /// Sign-ins wait for the phone.
    Login,
    /// Sign-ins and admin actions wait for the phone.
    LoginAndAdmin,
}

pub async fn mode(state: &AppState, user_id: i64) -> Mode {
    match setting_get(&state.db, &format!("phone_approval:{user_id}")).await.ok().flatten().as_deref() {
        Some("login") => Mode::Login,
        Some("login+admin") => Mode::LoginAndAdmin,
        _ => Mode::Off,
    }
}

async fn phones(state: &AppState, user_id: i64) -> ApiResult<Vec<(i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT d.id, d.device_name FROM companion_devices d JOIN api_tokens t ON t.id = d.api_token_id
         WHERE d.user_id = ? AND t.revoked = 0 AND t.scopes != 'lost' AND d.lost_at IS NULL AND d.wiped_at IS NULL
           AND (t.expires_at IS NULL OR t.expires_at > unixepoch()) AND d.platform = 'android' ORDER BY d.created_at",
    )
    .bind(user_id)
    .fetch_all(&state.db)
    .await?)
}

fn random_u32() -> u32 {
    OsRng.next_u32()
}

fn nonce() -> String {
    let mut b = [0u8; 18];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// Creates a request and returns what the waiting browser needs.
pub async fn create(state: &AppState, user_id: i64, kind: &str, summary: &str, ip: Option<String>, agent: Option<String>) -> ApiResult<Value> {
    let code = 10 + (random_u32() % 90) as i64;
    let nonce = nonce();
    let now = db::now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO approval_requests (user_id, kind, summary, ip, agent, code, nonce, created_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(kind)
    .bind(summary)
    .bind(&ip)
    .bind(agent.as_deref().map(|a| a.chars().take(200).collect::<String>()))
    .bind(code)
    .bind(&nonce)
    .bind(now)
    .bind(now + TTL_SECS)
    .fetch_one(&state.db)
    .await?;
    let _ = sqlx::query("DELETE FROM approval_requests WHERE expires_at < ?").bind(now - 86_400).execute(&state.db).await;
    Ok(json!({ "id": id, "nonce": nonce, "code": code, "expiresAt": now + TTL_SECS, "summary": summary }))
}

/// Uses up an approved request: true when `id`+`nonce` belong to `user_id`,
/// match `kind` (and `summary` when given), were approved, haven't expired
/// and weren't used before.
pub async fn consume(state: &AppState, user_id: i64, id: i64, nonce: &str, kind: &str, summary: Option<&str>) -> ApiResult<bool> {
    let res = sqlx::query(
        "UPDATE approval_requests SET consumed = 1
         WHERE id = ? AND nonce = ? AND user_id = ? AND kind = ? AND status = 'approved' AND consumed = 0
           AND expires_at >= ? AND (? IS NULL OR summary = ?)",
    )
    .bind(id)
    .bind(nonce)
    .bind(user_id)
    .bind(kind)
    .bind(db::now() - 60)
    .bind(summary)
    .bind(summary)
    .execute(&state.db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Guard for admin actions. With "sign-ins and admin actions" on, a request
/// from the web dashboard must carry `X-Feather-Approval: <id>:<nonce>` for an
/// approved request about this exact action; otherwise one is created and the
/// handler answers 428 so the dashboard can wait for the phone and retry.
/// Phones and API tokens are not asked (they already hold a device key).
pub async fn guard(state: &AppState, user: &AuthUser, headers: &HeaderMap, action: &str) -> ApiResult<()> {
    if user.token_id.is_some() || mode(state, user.id).await != Mode::LoginAndAdmin {
        return Ok(());
    }
    if phones(state, user.id).await?.is_empty() {
        return Ok(());
    }
    if let Some((id, nonce)) = headers
        .get("x-feather-approval")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(':'))
        .and_then(|(i, n)| i.parse::<i64>().ok().map(|i| (i, n.to_string())))
        && consume(state, user.id, id, &nonce, "admin", Some(action)).await?
    {
        return Ok(());
    }
    let agent = headers.get("user-agent").and_then(|v| v.to_str().ok()).map(str::to_string);
    let req = create(state, user.id, "admin", action, None, agent).await?;
    Err(AppError::ApprovalRequired(req))
}

// ---------------------------------------------------------------------------
// Waiting browser
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct NonceQuery {
    nonce: String,
}

/// `GET /api/auth/approvals/{id}?nonce=` — pending | approved | denied | expired.
pub async fn status(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<NonceQuery>) -> ApiResult<Json<Value>> {
    let row: Option<(String, i64)> = sqlx::query_as("SELECT status, expires_at FROM approval_requests WHERE id = ? AND nonce = ?")
        .bind(id)
        .bind(&q.nonce)
        .fetch_optional(&state.db)
        .await?;
    let Some((status, expires)) = row else { return Err(AppError::NotFound) };
    let status = if status == "pending" && expires < db::now() { "expired".to_string() } else { status };
    Ok(Json(json!({ "status": status })))
}

// ---------------------------------------------------------------------------
// Phone
// ---------------------------------------------------------------------------

/// Three numbers to choose from, one of them right, in a stable shuffled order.
fn choices(code: i64, id: i64) -> Vec<i64> {
    let a = 10 + (code - 10 + 31 + id % 7) % 90;
    let mut b = 10 + (code - 10 + 59 + id % 11) % 90;
    if b == a {
        b = 10 + (b - 10 + 13) % 90;
    }
    let mut v = vec![code, a, b];
    v.rotate_left((id % 3) as usize);
    v
}

/// `GET /api/v1/approvals` — what is waiting for this phone's owner.
pub async fn pending(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    type Row = (i64, String, String, Option<String>, Option<String>, i64, i64, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, kind, summary, ip, agent, code, created_at, expires_at FROM approval_requests
         WHERE user_id = ? AND status = 'pending' AND expires_at >= ? ORDER BY id DESC LIMIT 5",
    )
    .bind(user.id)
    .bind(db::now())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|(id, kind, summary, ip, agent, code, created, expires)| json!({
                "id": id, "kind": kind, "summary": summary, "ip": ip, "agent": agent,
                "createdAt": created, "expiresAt": expires, "choices": choices(code, id),
            }))
            .collect::<Vec<_>>()
    )))
}

#[derive(Deserialize)]
pub struct Decision {
    approve: bool,
    #[serde(default)]
    code: Option<i64>,
}

/// `POST /api/v1/approvals/{id}` — approve (with the matching number) or deny.
pub async fn decide(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(d): Json<Decision>) -> ApiResult<Json<Value>> {
    let Some(token_id) = user.token_id else {
        return Err(AppError::Forbidden("Approvals are answered from the Feather phone app".into()));
    };
    let device: Option<(i64, String)> = sqlx::query_as("SELECT id, device_name FROM companion_devices WHERE api_token_id = ? AND user_id = ?")
        .bind(token_id)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?;
    let Some((device_id, device_name)) = device else { return Err(AppError::Forbidden("This device can't approve".into())) };
    let row: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT code, kind, summary FROM approval_requests WHERE id = ? AND user_id = ? AND status = 'pending' AND expires_at >= ?",
    )
    .bind(id)
    .bind(user.id)
    .bind(db::now())
    .fetch_optional(&state.db)
    .await?;
    let Some((code, kind, summary)) = row else { return Err(AppError::Conflict("This request has expired or was already answered".into())) };
    let approve = d.approve && d.code == Some(code);
    let status = if approve { "approved" } else { "denied" };
    sqlx::query("UPDATE approval_requests SET status = ?, decided_at = ?, device_id = ? WHERE id = ?")
        .bind(status)
        .bind(db::now())
        .bind(device_id)
        .bind(id)
        .execute(&state.db)
        .await?;
    let detail = format!("{kind}: {summary} ({device_name})");
    db::audit(&state.db, Some(&user.username), &format!("approval.{status}"), Some(&detail), None).await;
    if d.approve && !approve {
        return Err(AppError::BadRequest("That number didn't match, so the request was denied".into()));
    }
    Ok(Json(json!({ "status": status })))
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// `GET /api/auth/phone-approval` — the user's setting and their phones.
pub async fn get_settings(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let m = match mode(&state, user.id).await {
        Mode::Off => "off",
        Mode::Login => "login",
        Mode::LoginAndAdmin => "login+admin",
    };
    let phones: Vec<Value> = phones(&state, user.id).await?.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    let codes_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recovery_codes WHERE user_id = ? AND used_at IS NULL")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({ "mode": m, "phones": phones, "recoveryCodesLeft": codes_left, "totpEnabled": user.totp_enabled })))
}

#[derive(Deserialize)]
pub struct SetMode {
    mode: String,
}

/// `PUT /api/auth/phone-approval` — off | login | login+admin. Turning it on
/// needs a paired phone; without 2FA codes or spare recovery codes, a fresh set
/// of recovery codes is made and returned once (so a lost phone never locks
/// the account).
pub async fn set_settings(user: AuthUser, State(state): State<AppState>, headers: HeaderMap, Json(body): Json<SetMode>) -> ApiResult<Json<Value>> {
    if user.token_id.is_some() {
        return Err(AppError::Forbidden("Change this from the web dashboard".into()));
    }
    if !matches!(body.mode.as_str(), "off" | "login" | "login+admin") {
        return Err(AppError::BadRequest("Choose off, sign-ins, or sign-ins and admin actions".into()));
    }
    // Turning protection down is itself an admin action.
    if body.mode != "login+admin" {
        guard(&state, &user, &headers, "Change phone approval settings").await?;
    }
    let mut recovery_codes: Option<Vec<String>> = None;
    if body.mode != "off" {
        if phones(&state, user.id).await?.is_empty() {
            return Err(AppError::BadRequest("Sign in to the Feather app on your phone first".into()));
        }
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recovery_codes WHERE user_id = ? AND used_at IS NULL")
            .bind(user.id)
            .fetch_one(&state.db)
            .await?;
        if !user.totp_enabled && left == 0 {
            let codes = totp::generate_recovery_codes();
            for c in &codes {
                sqlx::query("INSERT INTO recovery_codes (user_id, code_hash) VALUES (?, ?)")
                    .bind(user.id)
                    .bind(totp::hash_recovery_code(user.id, c))
                    .execute(&state.db)
                    .await?;
            }
            recovery_codes = Some(codes);
        }
    }
    setting_set(&state.db, &format!("phone_approval:{}", user.id), &body.mode).await?;
    db::audit(&state.db, Some(&user.username), "auth.phone_approval", Some(&body.mode), None).await;
    Ok(Json(json!({ "mode": body.mode, "recoveryCodes": recovery_codes })))
}

/// For sign-in: does this account need the phone, and is a TOTP code an alternative?
pub async fn login_needs_phone(state: &AppState, user_id: i64) -> ApiResult<bool> {
    Ok(mode(state, user_id).await != Mode::Off && !phones(state, user_id).await?.is_empty())
}

#[cfg(test)]
mod tests {
    use super::choices;

    #[test]
    fn choices_hold_the_code_once() {
        for code in 10..100 {
            for id in 1..40 {
                let c = choices(code, id);
                assert_eq!(c.len(), 3);
                assert_eq!(c.iter().filter(|x| **x == code).count(), 1, "{code} {id} {c:?}");
                assert!(c.iter().all(|x| (10..100).contains(x)));
                assert!(c[0] != c[1] && c[1] != c[2] && c[0] != c[2], "{c:?}");
            }
        }
    }
}
