//! Legacy access: if you stop signing in for a long time, the people you chose
//! get read-only access to the folders you chose.
//!
//! armed ──(no sign-in for N days)──▶ warned ──(14 more days, no "I'm fine")──▶ released
//!   ▲                                   │
//!   └──────── any sign-in or "I'm fine" ┘
//!
//! Each trusted person gets a code from you in advance (shown once, stored
//! hashed). Until the plan is released the codes open nothing.

use axum::{
    Json,
    extract::{Path, Query, Request, State},
    http::HeaderMap,
    response::Response,
};
use rand_core::{OsRng, RngCore};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

/// Days between the warning and the release.
const GRACE_DAYS: i64 = 14;

fn hash_code(code: &str) -> String {
    let norm: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
    hex::encode(Sha256::digest(format!("feather-legacy:{norm}").as_bytes()))
}

fn new_code() -> String {
    const ALPHA: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut b = [0u8; 12];
    OsRng.fill_bytes(&mut b);
    let s: String = b.iter().map(|x| ALPHA[(*x as usize) % ALPHA.len()] as char).collect();
    format!("{}-{}-{}", &s[..4], &s[4..8], &s[8..])
}

/// When the owner was last active: last sign-in or last audited action.
async fn last_active(state: &AppState, user_id: i64) -> ApiResult<i64> {
    let (login, name): (Option<i64>, String) = sqlx::query_as("SELECT last_login_at, username FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_one(&state.db)
        .await?;
    let audit: Option<i64> = sqlx::query_scalar("SELECT MAX(ts) FROM audit_log WHERE username = ? AND action NOT LIKE 'legacy.%'")
        .bind(&name)
        .fetch_one(&state.db)
        .await?;
    Ok(login.unwrap_or(0).max(audit.unwrap_or(0)))
}

/// One step of the state machine for one plan. Returns the new state.
pub fn next_state(state: &str, days: i64, last_active: i64, warned_at: Option<i64>, now: i64) -> &'static str {
    let idle = now - last_active;
    match state {
        "armed" if idle > days * 86_400 => "warned",
        "warned" if last_active > warned_at.unwrap_or(0) => "armed",
        "warned" if now - warned_at.unwrap_or(now) > GRACE_DAYS * 86_400 => "released",
        "armed" => "armed",
        "warned" => "warned",
        "released" => "released",
        _ => "off",
    }
}

pub fn spawn_watcher(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(120)).await;
        loop {
            let _ = tick(&state).await;
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });
}

async fn tick(state: &AppState) -> ApiResult<()> {
    let plans: Vec<(i64, i64, String, Option<i64>)> =
        sqlx::query_as("SELECT user_id, days, state, warned_at FROM legacy_plans WHERE state IN ('armed','warned')")
            .fetch_all(&state.db)
            .await?;
    let now = db::now();
    for (uid, days, st, warned_at) in plans {
        let active = last_active(state, uid).await?;
        let next = next_state(&st, days, active, warned_at, now);
        if next == st {
            continue;
        }
        match next {
            "warned" => {
                sqlx::query("UPDATE legacy_plans SET state = 'warned', warned_at = ? WHERE user_id = ?").bind(now).bind(uid).execute(&state.db).await?;
                super::pulse::emit_event(
                    state,
                    "critical",
                    "legacy",
                    "Are you OK? Legacy access starts in 14 days",
                    Some("You haven't signed in for a long time. Sign in to Feather (or press \"I'm fine\" in Settings → Legacy access) to cancel. Otherwise the people you chose get read-only access to the folders you chose."),
                    0,
                )
                .await;
            }
            "armed" => {
                sqlx::query("UPDATE legacy_plans SET state = 'armed', warned_at = NULL WHERE user_id = ?").bind(uid).execute(&state.db).await?;
            }
            "released" => {
                sqlx::query("UPDATE legacy_plans SET state = 'released', released_at = ? WHERE user_id = ?").bind(now).bind(uid).execute(&state.db).await?;
                super::pulse::emit_event(state, "critical", "legacy", "Legacy access is now open", Some("The people you chose can now open the folders you chose, read-only."), 0).await;
            }
            _ => {}
        }
        db::audit(&state.db, None, &format!("legacy.{next}"), Some(&format!("user {uid}")), None).await;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Owner
// ---------------------------------------------------------------------------

/// `GET /api/legacy` — your plan and trusted people.
pub async fn get_plan(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    type PlanRow = (i64, String, String, Option<i64>, Option<i64>);
    let plan: Option<PlanRow> =
        sqlx::query_as("SELECT days, folders, state, warned_at, released_at FROM legacy_plans WHERE user_id = ?")
            .bind(user.id)
            .fetch_optional(&state.db)
            .await?;
    let contacts: Vec<(i64, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, name, created_at, last_opened_at FROM legacy_contacts WHERE user_id = ? ORDER BY id")
            .bind(user.id)
            .fetch_all(&state.db)
            .await?;
    let (days, folders, st, warned, released) = plan.unwrap_or((90, "[]".into(), "off".into(), None, None));
    Ok(Json(json!({
        "days": days, "folders": serde_json::from_str::<Value>(&folders).unwrap_or(json!([])), "state": st,
        "warnedAt": warned, "releasedAt": released, "graceDays": GRACE_DAYS, "lastActiveAt": last_active(&state, user.id).await?,
        "contacts": contacts.into_iter().map(|(id, name, at, opened)| json!({ "id": id, "name": name, "createdAt": at, "lastOpenedAt": opened })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct PlanIn {
    enabled: bool,
    days: i64,
    folders: Vec<String>,
}

/// `PUT /api/legacy` — turn on/off, choose the waiting time and the folders.
pub async fn put_plan(user: AuthUser, State(state): State<AppState>, headers: HeaderMap, Json(p): Json<PlanIn>) -> ApiResult<Json<Value>> {
    if user.token_id.is_some() {
        return Err(AppError::Forbidden("Change legacy access from the web dashboard".into()));
    }
    super::approvals::guard(&state, &user, &headers, "Change legacy access").await?;
    if !(30..=730).contains(&p.days) {
        return Err(AppError::BadRequest("Choose between 30 days and 2 years".into()));
    }
    let root = super::files::Root::open(&state)?;
    for f in &p.folders {
        root.existing(f)?;
    }
    let state_val = if p.enabled { "armed" } else { "off" };
    sqlx::query(
        "INSERT INTO legacy_plans (user_id, days, folders, state, updated_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(user_id) DO UPDATE SET days = excluded.days, folders = excluded.folders, state = excluded.state,
           warned_at = NULL, released_at = NULL, updated_at = excluded.updated_at",
    )
    .bind(user.id)
    .bind(p.days)
    .bind(serde_json::to_string(&p.folders).unwrap_or_else(|_| "[]".into()))
    .bind(state_val)
    .bind(db::now())
    .execute(&state.db)
    .await?;
    db::audit(&state.db, Some(&user.username), "legacy.plan", Some(&format!("{state_val}, {} days", p.days)), None).await;
    get_plan(user, State(state)).await
}

/// `POST /api/legacy/fine` — "I'm fine": back to waiting.
pub async fn im_fine(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    sqlx::query("UPDATE legacy_plans SET state = 'armed', warned_at = NULL, released_at = NULL WHERE user_id = ? AND state IN ('warned','released')")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "auth.im_fine", None, None).await;
    get_plan(user, State(state)).await
}

#[derive(Deserialize)]
pub struct ContactIn {
    name: String,
}

/// `POST /api/legacy/contacts` — add a trusted person; their code is shown once.
pub async fn add_contact(user: AuthUser, State(state): State<AppState>, headers: HeaderMap, Json(c): Json<ContactIn>) -> ApiResult<Json<Value>> {
    super::approvals::guard(&state, &user, &headers, "Add a legacy contact").await?;
    let name = c.name.trim();
    if name.is_empty() || name.len() > 60 {
        return Err(AppError::BadRequest("Give the person a name".into()));
    }
    let code = new_code();
    let id: i64 = sqlx::query_scalar("INSERT INTO legacy_contacts (user_id, name, code_hash, created_at) VALUES (?, ?, ?, ?) RETURNING id")
        .bind(user.id)
        .bind(name)
        .bind(hash_code(&code))
        .bind(db::now())
        .fetch_one(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "legacy.contact_added", Some(name), None).await;
    Ok(Json(json!({ "id": id, "name": name, "code": code })))
}

/// `DELETE /api/legacy/contacts/{id}`
pub async fn remove_contact(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM legacy_contacts WHERE id = ? AND user_id = ?").bind(id).bind(user.id).execute(&state.db).await?;
    Ok(Json(json!({ "ok": true })))
}

/// `GET /api/legacy/dry-run` — what would happen, with dates, if you stopped today.
pub async fn dry_run(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let plan: Option<(i64, String)> = sqlx::query_as("SELECT days, folders FROM legacy_plans WHERE user_id = ?").bind(user.id).fetch_optional(&state.db).await?;
    let (days, folders) = plan.unwrap_or((90, "[]".into()));
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM legacy_contacts WHERE user_id = ?").bind(user.id).fetch_all(&state.db).await?;
    let now = db::now();
    Ok(Json(json!({
        "warnAt": now + days * 86_400,
        "releaseAt": now + (days + GRACE_DAYS) * 86_400,
        "contacts": names,
        "folders": serde_json::from_str::<Value>(&folders).unwrap_or(json!([])),
    })))
}

// ---------------------------------------------------------------------------
// Trusted person (no account): code → read-only browsing once released
// ---------------------------------------------------------------------------

async fn open_with_code(state: &AppState, code: &str) -> ApiResult<(i64, Vec<String>)> {
    let row: Option<(i64, i64, String, String)> = sqlx::query_as(
        "SELECT c.id, p.user_id, p.state, p.folders FROM legacy_contacts c JOIN legacy_plans p ON p.user_id = c.user_id WHERE c.code_hash = ?",
    )
    .bind(hash_code(code))
    .fetch_optional(&state.db)
    .await?;
    // Same answer whether the code is wrong or the plan isn't released.
    let Some((cid, _uid, st, folders)) = row.filter(|r| r.2 == "released") else {
        return Err(AppError::Forbidden("This code doesn't open anything right now".into()));
    };
    let _ = st;
    sqlx::query("UPDATE legacy_contacts SET last_opened_at = ? WHERE id = ?").bind(db::now()).bind(cid).execute(&state.db).await?;
    Ok((cid, serde_json::from_str(&folders).unwrap_or_default()))
}

fn code_from(headers: &HeaderMap) -> String {
    headers.get("x-legacy-code").and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
}

#[derive(Deserialize)]
pub struct PathQuery {
    #[serde(default)]
    path: String,
}

/// `GET /api/legacy/browse?path=` (header `X-Legacy-Code`) — folders and files, read-only.
pub async fn browse(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<PathQuery>) -> ApiResult<Json<Value>> {
    let (_, folders) = open_with_code(&state, &code_from(&headers)).await?;
    if q.path.is_empty() {
        return Ok(Json(json!({ "path": "", "entries": folders.iter().map(|f| json!({ "name": f, "path": f, "dir": true })).collect::<Vec<_>>() })));
    }
    if !folders.iter().any(|f| q.path == *f || q.path.starts_with(&format!("{}/", f.trim_end_matches('/')))) {
        return Err(AppError::Forbidden("That folder isn't shared with you".into()));
    }
    let root = super::files::Root::open(&state)?;
    let dir = root.existing(&q.path)?;
    let mut entries = Vec::new();
    for e in std::fs::read_dir(&dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let meta = e.metadata()?;
        entries.push(json!({ "name": name, "path": format!("{}/{name}", q.path.trim_end_matches('/')), "dir": meta.is_dir(), "size": meta.len() }));
    }
    entries.sort_by(|a, b| (!a["dir"].as_bool().unwrap_or(false), a["name"].as_str().unwrap_or("")).cmp(&(!b["dir"].as_bool().unwrap_or(false), b["name"].as_str().unwrap_or(""))));
    Ok(Json(json!({ "path": q.path, "entries": entries })))
}

/// `GET /api/legacy/download?path=&code=` — one file.
pub async fn download(State(state): State<AppState>, Query(q): Query<PathQuery>, headers: HeaderMap, request: Request) -> ApiResult<Response> {
    let code = {
        let h = code_from(&headers);
        if h.is_empty() {
            request.uri().query().and_then(|qs| qs.split('&').find_map(|kv| kv.strip_prefix("code="))).map(|c| c.replace("%2D", "-")).unwrap_or_default()
        } else {
            h
        }
    };
    let (_, folders) = open_with_code(&state, &code).await?;
    if !folders.iter().any(|f| q.path.starts_with(&format!("{}/", f.trim_end_matches('/')))) {
        return Err(AppError::Forbidden("That file isn't shared with you".into()));
    }
    let file = super::files::Root::open(&state)?.existing(&q.path)?;
    super::files::serve_file(file, false, request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine() {
        let d = 86_400;
        // Active recently: stays armed.
        assert_eq!(next_state("armed", 90, 1000 * d, None, 1050 * d), "armed");
        // 91 days idle: warned.
        assert_eq!(next_state("armed", 90, 1000 * d, None, 1091 * d), "warned");
        // Signed in after the warning: back to armed.
        assert_eq!(next_state("warned", 90, 1095 * d, Some(1091 * d), 1096 * d), "armed");
        // 15 days after the warning, still idle: released.
        assert_eq!(next_state("warned", 90, 1000 * d, Some(1091 * d), 1106 * d), "released");
        assert_eq!(next_state("off", 90, 0, None, 1106 * d), "off");
    }

    #[test]
    fn codes() {
        let c = new_code();
        assert_eq!(c.len(), 14);
        assert_eq!(hash_code(&c), hash_code(&c.to_lowercase().replace('-', " ")));
    }
}
