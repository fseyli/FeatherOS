//! Companion Client Device Registry & Scoped Device Tokens (Wave 4).
//!
//! Issues long-lived revocable `fth_...` Bearer tokens for Feather Windows and
//! Android companion clients, linked to `api_tokens` so the standard `AuthUser`
//! extractor enforces role & scope checks uniformly.

use std::net::SocketAddr;

use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    auth::{AuthUser, verify_password},
    db,
    error::{ApiResult, AppError},
    state::AppState,
    totp,
};

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IssueDeviceTokenBody {
    pub username: String,
    pub password: String,
    pub totp_code: Option<String>,
    pub device_name: String,
    /// `"windows"`, `"android"`, `"macos"`, or `"linux"`
    pub platform: String,
}

#[derive(Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompanionDevice {
    pub id: i64,
    pub device_name: String,
    pub platform: String,
    pub token_prefix: String,
    pub last_seen_at: Option<i64>,
    pub last_ip: Option<String>,
    pub created_at: i64,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IssuedDeviceToken {
    pub device_id: i64,
    pub device_name: String,
    pub platform: String,
    pub token: String,
    pub token_prefix: String,
    pub scopes: Vec<String>,
}

/// Authenticate once and issue a revocable Bearer device token for a Feather companion client.
#[utoipa::path(
    post,
    path = "/api/v1/auth/device-token",
    tag = "companion",
    request_body = IssueDeviceTokenBody,
    responses(
        (status = 200, body = IssuedDeviceToken),
        (status = 401, description = "invalid credentials or TOTP required")
    )
)]
pub async fn issue_device_token(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<IssueDeviceTokenBody>,
) -> ApiResult<Json<IssuedDeviceToken>> {
    let device_name = body.device_name.trim().to_owned();
    if device_name.is_empty() || device_name.len() > 64 {
        return Err(AppError::BadRequest("deviceName must be 1–64 characters".into()));
    }
    if !matches!(body.platform.as_str(), "windows" | "android" | "macos" | "linux") {
        return Err(AppError::BadRequest("platform must be windows, android, macos, or linux".into()));
    }

    type UserRow = (i64, String, String, String, Option<String>, i64);
    let user: Option<UserRow> = sqlx::query_as(
        "SELECT id, username, password_hash, role, totp_secret, totp_enabled FROM users WHERE username = ?",
    )
    .bind(body.username.trim())
    .fetch_optional(&state.db)
    .await?;
    let Some((user_id, username, pw_hash, role, totp_secret, totp_enabled)) = user else {
        return Err(AppError::Unauthorized);
    };

    let pw_ok = verify_password(body.password, pw_hash)
        .await
        .map_err(AppError::Internal)?;
    if !pw_ok {
        return Err(AppError::Unauthorized);
    }

    if totp_enabled != 0 {
        let code = body.totp_code.as_deref().unwrap_or("");
        let secret = totp_secret.as_deref().unwrap_or("");
        if code.is_empty() || !totp::verify_code(secret, code, db::now() as u64) {
            return Err(AppError::Unauthorized);
        }
    }

    let mut raw = [0u8; 24];
    OsRng.fill_bytes(&mut raw);
    let token = format!("fth_{}", hex::encode(raw));
    let token_prefix = token[..12].to_owned();
    let token_hash = hex::encode(Sha256::digest(token.as_bytes()));

    let scopes = if role == "admin" {
        vec!["read".into(), "files".into(), "apps".into(), "storage".into(), "admin".into()]
    } else if role == "viewer" {
        vec!["read".into()]
    } else {
        vec!["read".into(), "files".into()]
    };
    let scopes_str = scopes.join(",");
    let now = db::now();

    let mut tx = state.db.begin().await?;
    let tok_res = sqlx::query(
        "INSERT INTO api_tokens (user_id, name, token_hash, prefix, scopes, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(format!("Companion: {device_name} ({})", body.platform))
    .bind(&token_hash)
    .bind(&token_prefix)
    .bind(&scopes_str)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let api_token_id = tok_res.last_insert_rowid();

    let dev_res = sqlx::query(
        "INSERT INTO companion_devices (user_id, api_token_id, device_name, platform, last_seen_at, last_ip, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(api_token_id)
    .bind(&device_name)
    .bind(&body.platform)
    .bind(now)
    .bind(addr.ip().to_string())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    db::audit(
        &state.db,
        Some(&username),
        "companion.device_paired",
        Some(&format!("{device_name} ({})", body.platform)),
        Some(addr.ip()),
    )
    .await;

    Ok(Json(IssuedDeviceToken {
        device_id: dev_res.last_insert_rowid(),
        device_name,
        platform: body.platform,
        token,
        token_prefix,
        scopes,
    }))
}

/// List companion devices registered for the current user (or all devices for admins).
#[utoipa::path(
    get,
    path = "/api/v1/auth/device-tokens",
    tag = "companion",
    responses((status = 200, body = [CompanionDevice]))
)]
pub async fn list_devices(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<CompanionDevice>>> {
    let devices: Vec<CompanionDevice> = if user.role == "admin" {
        sqlx::query_as(
            "SELECT d.id, d.device_name, d.platform, t.prefix AS token_prefix,
                    COALESCE(t.last_used_at, d.last_seen_at) AS last_seen_at, d.last_ip, d.created_at
             FROM companion_devices d JOIN api_tokens t ON t.id = d.api_token_id
             WHERE t.revoked = 0 ORDER BY d.created_at DESC",
        )
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query_as(
            "SELECT d.id, d.device_name, d.platform, t.prefix AS token_prefix,
                    COALESCE(t.last_used_at, d.last_seen_at) AS last_seen_at, d.last_ip, d.created_at
             FROM companion_devices d JOIN api_tokens t ON t.id = d.api_token_id
             WHERE d.user_id = ? AND t.revoked = 0 ORDER BY d.created_at DESC",
        )
        .bind(user.id)
        .fetch_all(&state.db)
        .await?
    };
    Ok(Json(devices))
}

/// Instantly revoke a companion device and its Bearer token.
#[utoipa::path(
    delete,
    path = "/api/v1/auth/device-token/{id}",
    tag = "companion",
    params(("id" = i64, Path)),
    responses((status = 200, description = "device revoked"), (status = 404, description = "not found"))
)]
pub async fn revoke_device(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    headers: axum::http::HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    super::approvals::guard(&state, &user, &headers, &format!("Remove device #{id}")).await?;
    let row: Option<(i64, i64, String)> = sqlx::query_as(
        "SELECT user_id, api_token_id, device_name FROM companion_devices WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some((owner_id, token_id, device_name)) = row else {
        return Err(AppError::NotFound);
    };
    if owner_id != user.id && user.role != "admin" {
        return Err(AppError::Forbidden("cannot revoke another user's device".into()));
    }

    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE api_tokens SET revoked = 1 WHERE id = ?")
        .bind(token_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM companion_devices WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    db::audit(&state.db, Some(&user.username), "companion.device_revoked", Some(&device_name), Some(addr.ip())).await;
    Ok(Json(json!({ "revoked": true })))
}
