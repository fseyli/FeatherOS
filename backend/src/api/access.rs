//! Direct file access is separate from public links, SMB and library grants.
//! Keep device ownership in the existing settings table so the previous
//! server can reopen this database without a migration history mismatch.
use crate::{
    auth::AuthUser,
    error::{ApiResult, AppError},
    state::AppState,
};
use std::path::{Path, PathBuf};

const PREFIX: &str = "sync_owner:";

fn owner_key(device: &str) -> String {
    if cfg!(windows) {
        format!("{PREFIX}{}", device.to_ascii_lowercase())
    } else {
        format!("{PREFIX}{device}")
    }
}

pub(super) async fn sync_owner(state: &AppState, user: &AuthUser, device: &str) -> ApiResult<()> {
    user.require_scope("files")?;
    let key = owner_key(device);
    let path = state.cfg.files_root.join("Backups").join(device);
    // A pre-upgrade directory carries no reliable user identity. Never let
    // another account adopt one just by supplying its device name.
    if !path.try_exists()? || user.role == "admin" {
        sqlx::query("INSERT OR IGNORE INTO settings(key,value) VALUES(?,?)")
            .bind(&key)
            .bind(user.id.to_string())
            .execute(&state.db)
            .await?;
    }
    let owner: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key=?")
        .bind(&key)
        .fetch_optional(&state.db)
        .await?;
    if owner != Some(user.id.to_string()) {
        return Err(AppError::Forbidden(
            "This backup belongs to another account or needs ownership verification".into(),
        ));
    }
    Ok(())
}

pub(super) struct Access(Option<Vec<PathBuf>>);

impl Access {
    pub(super) async fn for_user(state: &AppState, user: &AuthUser) -> ApiResult<Self> {
        user.require_scope("read")?;
        if user.role == "admin" {
            return Ok(Self(None));
        }
        let keys: Vec<String> = sqlx::query_scalar(
            "SELECT key FROM settings WHERE key GLOB 'sync_owner:*' AND value=?",
        )
        .bind(user.id.to_string())
        .fetch_all(&state.db)
        .await?;
        let root = state.cfg.files_root.canonicalize()?.join("Backups");
        let mut paths = Vec::new();
        if !keys.is_empty() && root.is_dir() && root.canonicalize()? == root {
            for entry in std::fs::read_dir(&root)? {
                let entry = entry?;
                if entry.file_type()?.is_dir()
                    && keys.contains(&owner_key(&entry.file_name().to_string_lossy()))
                {
                    paths.push(entry.path());
                }
            }
        }
        Ok(Self(Some(paths)))
    }

    pub(super) fn permits(&self, path: &Path, browse: bool) -> bool {
        self.0.as_ref().is_none_or(|roots| {
            roots
                .iter()
                .any(|root| path.starts_with(root) || (browse && root.starts_with(path)))
        })
    }

    pub(super) fn check(&self, path: &Path) -> ApiResult<()> {
        if self.permits(path, false) {
            Ok(())
        } else {
            Err(AppError::NotFound)
        }
    }
}
