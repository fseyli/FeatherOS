//! SMB (Samba) and NFS shares with per-user access.
//!
//! Shares live in the database; Feather renders them into its own files —
//! `/etc/samba/feather-shares.conf` (included from `smb.conf`) and
//! `/etc/exports.d/feather.exports` — and reloads the services. Nothing else
//! in the system configuration is touched.

use std::path::{Path as FsPath, PathBuf};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

pub use feather_core::{
    names::valid_unix_user,
    shares::{Share, valid_nfs_client, valid_share_name},
};
#[cfg(test)]
use feather_core::shares::{ShareUser, render_nfs, render_smb};

#[derive(sqlx::FromRow)]
struct ShareRow {
    id: i64,
    name: String,
    path: String,
    comment: String,
    smb: bool,
    nfs: bool,
    read_only: bool,
    guest: bool,
    smb_users: String,
    nfs_clients: String,
}

impl From<ShareRow> for Share {
    fn from(r: ShareRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            path: r.path,
            comment: r.comment,
            smb: r.smb,
            nfs: r.nfs,
            read_only: r.read_only,
            guest: r.guest,
            smb_users: serde_json::from_str(&r.smb_users).unwrap_or_default(),
            nfs_clients: r.nfs_clients,
            previous_versions: false,
        }
    }
}

async fn all_shares(state: &AppState) -> ApiResult<Vec<Share>> {
    let rows: Vec<ShareRow> = sqlx::query_as(
        "SELECT id, name, path, comment, smb, nfs, read_only, guest, smb_users, nfs_clients FROM shares ORDER BY name COLLATE NOCASE",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().map(Share::from).collect())
}

// ---------------------------------------------------------------------------
// Validation and rendering
// ---------------------------------------------------------------------------

/// The share path, canonical and inside the file manager root.
fn check_path(state: &AppState, path: &str) -> ApiResult<PathBuf> {
    let root = std::fs::canonicalize(&state.cfg.files_root)
        .map_err(|_| AppError::Unavailable(format!("{} does not exist", state.cfg.files_root.display())))?;
    let resolved = std::fs::canonicalize(path).map_err(|_| AppError::BadRequest(format!("{path} does not exist")))?;
    if !resolved.starts_with(&root) || !resolved.is_dir() {
        return Err(AppError::BadRequest(format!("shares must be folders inside {}", root.display())));
    }
    Ok(resolved)
}

fn validate(state: &AppState, share: &mut Share) -> ApiResult<()> {
    share.name = share.name.trim().to_owned();
    share.comment = share.comment.trim().replace(['\n', '\r'], " ");
    if !valid_share_name(&share.name) {
        return Err(AppError::BadRequest("share names use up to 32 letters, digits, spaces, '-', '_' or '.'".into()));
    }
    if !share.smb && !share.nfs {
        return Err(AppError::BadRequest("enable SMB, NFS or both".into()));
    }
    share.path = check_path(state, &share.path)?.to_string_lossy().into_owned();
    feather_core::volumes::require(std::path::Path::new(&share.path),false)?;
    if share.path.contains(['\n', '"']) {
        return Err(AppError::BadRequest("the folder path contains unsupported characters".into()));
    }
    for u in &share.smb_users {
        if !valid_unix_user(&u.user) {
            return Err(AppError::BadRequest(format!("`{}` is not a valid user name", u.user)));
        }
    }
    if share.smb && !share.guest && share.smb_users.is_empty() {
        return Err(AppError::BadRequest("add at least one user or allow guest access".into()));
    }
    share.nfs_clients = share.nfs_clients.split_whitespace().collect::<Vec<_>>().join(" ");
    if share.nfs {
        if share.nfs_clients.is_empty() {
            return Err(AppError::BadRequest("list the NFS clients allowed to connect, e.g. 192.168.1.0/24".into()));
        }
        if let Some(bad) = share.nfs_clients.split(' ').find(|c| !valid_nfs_client(c)) {
            return Err(AppError::BadRequest(format!("`{bad}` is not a valid NFS client")));
        }
    }
    Ok(())
}

/// Hand the shares to the agent, which renders and applies them. Missing
/// services are reported as warnings so shares can be prepared before
/// installing them.
pub(crate) async fn apply_all(state: &AppState) -> ApiResult<Vec<String>> {
    apply(state).await
}

/// Regenerate exports on restart and when a missing dependency returns.
/// The agent independently checks the mount before publishing each share.
pub(crate) fn watch_mounts(state: AppState) {
    tokio::spawn(async move {
        let mut previous = None;
        loop {
            if let Ok(shares) = all_shares(&state).await {
                let blocked: Vec<_> = shares.iter().filter(|s| {
                    feather_core::volumes::require(FsPath::new(&s.path), false).is_err()
                }).map(|s| s.id).collect();
                if shares.is_empty() {
                    previous = Some(blocked);
                } else if previous.as_ref() != Some(&blocked) {
                    match apply(&state).await {
                        Ok(_) => previous = Some(blocked),
                        Err(err) => tracing::warn!(%err, "could not reconcile share mounts"),
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        }
    });
}

async fn apply(state: &AppState) -> ApiResult<Vec<String>> {
    let shares = all_shares(state).await?;
    let value = sys::agent()?.action(feather_core::protocol::Op::ApplyShares { shares }).await?;
    Ok(value
        .get("warnings")
        .and_then(|w| w.as_array())
        .map(|w| w.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default())
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharesOverview {
    shares: Vec<Share>,
    samba_installed: bool,
    nfs_installed: bool,
}

/// `GET /api/shares`
pub async fn list(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<SharesOverview>> {
    user.require_admin()?;
    Ok(Json(SharesOverview {
        shares: all_shares(&state).await?,
        samba_installed: FsPath::new(feather_core::policy::SMB_CONF).exists(),
        nfs_installed: FsPath::new("/etc/exports.d").is_dir() && FsPath::new("/usr/sbin/exportfs").exists(),
    }))
}

#[derive(Serialize)]
pub struct ApplyResult {
    warnings: Vec<String>,
}

/// `POST /api/shares`
pub async fn create(
    user: AuthUser,
    State(state): State<AppState>,
    Json(mut share): Json<Share>,
) -> ApiResult<(StatusCode, Json<ApplyResult>)> {
    user.require_admin()?;
    validate(&state, &mut share)?;
    let result = sqlx::query(
        "INSERT INTO shares (name, path, comment, smb, nfs, read_only, guest, smb_users, nfs_clients, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&share.name)
    .bind(&share.path)
    .bind(&share.comment)
    .bind(share.smb)
    .bind(share.nfs)
    .bind(share.read_only)
    .bind(share.guest)
    .bind(serde_json::to_string(&share.smb_users).unwrap_or_else(|_| "[]".into()))
    .bind(&share.nfs_clients)
    .bind(db::now())
    .execute(&state.db)
    .await;
    let id = match result {
        Ok(r) => r.last_insert_rowid(),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            return Err(AppError::Conflict(format!("a share named {} already exists", share.name)));
        }
        Err(e) => return Err(e.into()),
    };
    match apply(&state).await {
        Ok(warnings) => {
            db::audit(&state.db, Some(&user.username), "share.create", Some(&share.name), None).await;
            Ok((StatusCode::CREATED, Json(ApplyResult { warnings })))
        }
        Err(err) => {
            // Keep the database and the services in agreement.
            sqlx::query("DELETE FROM shares WHERE id = ?").bind(id).execute(&state.db).await?;
            let _ = apply(&state).await;
            Err(err)
        }
    }
}

/// `PUT /api/shares/{id}`
pub async fn update(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(mut share): Json<Share>,
) -> ApiResult<Json<ApplyResult>> {
    user.require_admin()?;
    validate(&state, &mut share)?;
    let previous = all_shares(&state).await?.into_iter().find(|s| s.id == id).ok_or(AppError::NotFound)?;
    let write = |s: &Share| {
        sqlx::query(
            "UPDATE shares SET name = ?, path = ?, comment = ?, smb = ?, nfs = ?, read_only = ?, guest = ?,
             smb_users = ?, nfs_clients = ? WHERE id = ?",
        )
        .bind(s.name.clone())
        .bind(s.path.clone())
        .bind(s.comment.clone())
        .bind(s.smb)
        .bind(s.nfs)
        .bind(s.read_only)
        .bind(s.guest)
        .bind(serde_json::to_string(&s.smb_users).unwrap_or_else(|_| "[]".into()))
        .bind(s.nfs_clients.clone())
        .bind(id)
    };
    write(&share).execute(&state.db).await.map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => AppError::Conflict("another share already has that name".into()),
        other => other.into(),
    })?;
    match apply(&state).await {
        Ok(warnings) => {
            db::audit(&state.db, Some(&user.username), "share.update", Some(&share.name), None).await;
            Ok(Json(ApplyResult { warnings }))
        }
        Err(err) => {
            write(&previous).execute(&state.db).await?;
            let _ = apply(&state).await;
            Err(err)
        }
    }
}

/// `DELETE /api/shares/{id}` — the folder and its files are not touched.
pub async fn remove(user: AuthUser, State(state): State<AppState>, headers: axum::http::HeaderMap, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    super::approvals::guard(&state, &user, &headers, &format!("Delete share #{id}")).await?;
    let result = sqlx::query("DELETE FROM shares WHERE id = ?").bind(id).execute(&state.db).await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    apply(&state).await?;
    db::audit(&state.db, Some(&user.username), "share.remove", Some(&id.to_string()), None).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// SMB users
// ---------------------------------------------------------------------------

/// `GET /api/shares/users` — accounts that can sign in to SMB shares.
pub async fn smb_users(user: AuthUser) -> ApiResult<Json<Vec<String>>> {
    user.require_admin()?;
    let out = match sys::run("pdbedit", ["-L"], None, sys::SHORT).await {
        Ok(out) if out.success() => out.stdout,
        Ok(_) | Err(AppError::Unavailable(_)) => return Ok(Json(Vec::new())),
        Err(err) => return Err(err),
    };
    let mut users: Vec<String> = out.lines().filter_map(|l| l.split(':').next()).map(str::to_owned).filter(|u| !u.is_empty()).collect();
    users.sort();
    Ok(Json(users))
}

#[derive(Deserialize)]
pub struct SmbUser {
    username: String,
    password: String,
}

/// `POST /api/shares/users` — create (or reset the password of) an SMB account.
/// A matching system user without a login shell or home is created if needed.
pub async fn set_smb_user(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SmbUser>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let name = body.username.trim();
    if !valid_unix_user(name) {
        return Err(AppError::BadRequest("user names use lowercase letters, digits, '-' and '_'".into()));
    }
    if body.password.chars().count() < 8 || body.password.contains('\n') {
        return Err(AppError::BadRequest("the password needs at least 8 characters".into()));
    }
    let exists = sys::run("id", ["-u", name], None, sys::SHORT).await.is_ok_and(|o| o.success());
    if !exists {
        sys::run_ok("useradd", ["--no-create-home", "--shell", "/usr/sbin/nologin", "--user-group", name], sys::SHORT).await?;
    }
    let input = format!("{0}\n{0}\n", body.password);
    let out = sys::run("smbpasswd", ["-s", "-a", name], Some(&input), sys::SHORT).await?;
    if !out.success() {
        return Err(AppError::BadRequest(format!("smbpasswd: {}", out.error_text())));
    }
    sys::run_ok("smbpasswd", ["-e", name], sys::SHORT).await?;
    db::audit(&state.db, Some(&user.username), "share.user_set", Some(name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/shares/users/{name}` — removes SMB access; the system user stays.
pub async fn remove_smb_user(user: AuthUser, State(state): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !valid_unix_user(&name) {
        return Err(AppError::BadRequest("invalid user name".into()));
    }
    sys::run_ok("smbpasswd", ["-x", name.as_str()], sys::SHORT).await?;
    db::audit(&state.db, Some(&user.username), "share.user_remove", Some(&name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share() -> Share {
        Share {
            id: 1,
            name: "Media".into(),
            path: "/DATA/Media".into(),
            comment: "Movies and music".into(),
            smb: true,
            nfs: true,
            read_only: false,
            guest: false,
            smb_users: vec![ShareUser { user: "alex".into(), write: true }, ShareUser { user: "tv".into(), write: false }],
            nfs_clients: "192.168.1.0/24 10.0.0.5".into(),
            previous_versions: false,
        }
    }

    #[test]
    fn renders_samba() {
        let text = render_smb(&[share()]);
        assert!(text.contains("[Media]"));
        assert!(text.contains("path = /DATA/Media"));
        assert!(text.contains("valid users = alex tv"));
        assert!(text.contains("write list = alex"));
        assert!(text.contains("read list = tv"));
        assert!(text.contains("guest ok = no"));
    }

    #[test]
    fn renders_nfs() {
        let mut s = share();
        s.read_only = true;
        let text = render_nfs(&[s]);
        assert!(text.contains("\"/DATA/Media\" 192.168.1.0/24(ro,sync,no_subtree_check,root_squash) 10.0.0.5(ro,"));
    }

    #[test]
    fn names() {
        assert!(valid_share_name("Media"));
        assert!(valid_share_name("Family Photos"));
        assert!(!valid_share_name("global"));
        assert!(!valid_share_name("a]b"));
        assert!(valid_unix_user("alex"));
        assert!(!valid_unix_user("Alex"));
        assert!(!valid_unix_user("-x"));
        assert!(valid_nfs_client("192.168.1.0/24"));
        assert!(valid_nfs_client("*.lan"));
        assert!(!valid_nfs_client("10.0.0.1(rw,no_root_squash)"));
    }
}
