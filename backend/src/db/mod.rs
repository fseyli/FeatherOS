//! SQLite connection pool, migrations and small shared queries.

mod checkpoint;

use std::{
    net::IpAddr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};

use crate::config::Config;

pub async fn connect(cfg: &Config) -> anyhow::Result<SqlitePool> {
    let path = cfg.db_path();
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Full)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await
        .with_context(|| format!("cannot open database {}", path.display()))?;

    let migrations = sqlx::migrate!("./migrations");
    let latest = migrations.iter().map(|m|m.version).max().unwrap_or_default();
    checkpoint::before_migration(&pool,&cfg.data_dir,latest).await?;
    stage_legacy_installer(&pool).await?;
    migrations.run(&pool)
        .await
        .context("database migration failed")?;

    restore_legacy_installer(&pool).await?;
    Ok(pool)
}

// Stage only the two-table schema shipped by the original installer. Keeping the
// staging tables until after migrations makes recovery safe across a restart.
async fn stage_legacy_installer(pool: &SqlitePool) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'
         AND name != '_sqlx_migrations' ORDER BY name"
    ).fetch_all(&mut *tx).await?;
    if tables == ["settings", "users"] {
        let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('users') ORDER BY cid")
            .fetch_all(&mut *tx).await?;
        let settings: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('settings') ORDER BY cid")
            .fetch_all(&mut *tx).await?;
        anyhow::ensure!(columns == ["id", "username", "password_hash", "role", "session_version", "created_at"]
            && settings == ["key", "value"], "unrecognized pre-migration database");
        sqlx::raw_sql("ALTER TABLE users RENAME TO installer_seed_users;
                       ALTER TABLE settings RENAME TO installer_seed_settings;").execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn restore_legacy_installer(pool: &SqlitePool) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let staged: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='installer_seed_users')")
        .fetch_one(&mut *tx).await?;
    if staged {
        sqlx::raw_sql("INSERT INTO users(id, username, password_hash, role, session_version, created_at)
            SELECT id, username, password_hash, role, session_version, created_at FROM installer_seed_users;
            INSERT INTO settings(key,value) SELECT key,value FROM installer_seed_settings
            WHERE true ON CONFLICT(key) DO UPDATE SET value=excluded.value;
            DROP TABLE installer_seed_users; DROP TABLE installer_seed_settings;").execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Seconds since the Unix epoch.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Append an entry to the audit log. Failures are logged and swallowed so an
/// audit hiccup never breaks the action being audited.
pub async fn audit(
    pool: &SqlitePool,
    username: Option<&str>,
    action: &str,
    detail: Option<&str>,
    ip: Option<IpAddr>,
) {
    let result = sqlx::query(
        "INSERT INTO audit_log (ts, username, action, detail, ip) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(now())
    .bind(username)
    .bind(action)
    .bind(detail)
    .bind(ip.map(|ip| ip.to_string()))
    .execute(pool)
    .await;
    if let Err(err) = result {
        tracing::warn!(error = %err, action, "failed to write audit log");
    }
}

#[cfg(test)]
pub(crate) async fn remove_test_dir(dir: &std::path::Path) {
    for attempt in 0..20 {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return,
            // SQLite workers can briefly hold the database open after pool shutdown on Windows.
            Err(err) if cfg!(windows) && err.raw_os_error() == Some(32) && attempt < 19 => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(err) => panic!("could not remove test directory: {err}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router, body::{Body, to_bytes}, extract::ConnectInfo,
        http::{Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use std::{net::SocketAddr, time::Duration};
    use tower::ServiceExt;

    #[tokio::test]
    async fn legacy_installer_account_can_sign_in_after_two_daemon_starts() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let nonce = std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("feather-legacy-test-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let cfg = Config { data_dir: dir.clone(), ..Config::default() };
        let options = SqliteConnectOptions::new().filename(cfg.db_path()).create_if_missing(true);
        let db = SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
        let password = "Local-test-admin-password!";
        let hash = crate::auth::hash_password(password.into()).await.unwrap();
        sqlx::raw_sql("CREATE TABLE users(id INTEGER PRIMARY KEY AUTOINCREMENT, username TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL, role TEXT NOT NULL DEFAULT 'admin', session_version INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL);
            CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
            INSERT INTO settings VALUES ('oobe_pending','true');")
            .execute(&db).await.unwrap();
        sqlx::query("INSERT INTO users VALUES (4,'owner',?,'admin',2,111)").bind(hash).execute(&db).await.unwrap();
        // Simulate an interruption between the legacy handoff and normal migrations.
        stage_legacy_installer(&db).await.unwrap();
        db.close().await;

        for _ in 0..2 {
            let db = connect(&cfg).await.unwrap();
            let state = crate::state::AppState::new(
                cfg.clone(), db.clone(), crate::auth::load_or_create_keys(&dir).unwrap(),
                crate::api::telemetry::spawn_sampler(Duration::from_secs(1)), None, reqwest::Client::new(),
            );
            let app = Router::new().nest("/api/v1", crate::api::router())
                .layer(axum::Extension(ConnectInfo("127.0.0.1:41000".parse::<SocketAddr>().unwrap())))
                .with_state(state);
            let response = app.clone().oneshot(Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"username":"OWNER","password":password}).to_string())).unwrap()).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let cookie = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap()
                .split(';').next().unwrap();
            for endpoint in ["/api/v1/auth/me", "/api/v1/backups/overview", "/api/v1/pulse/volumes", "/api/v1/system/compatibility"] {
                let response = app.clone().oneshot(Request::get(endpoint).header(header::COOKIE, cookie)
                    .body(Body::empty()).unwrap()).await.unwrap();
                assert_eq!(response.status(), StatusCode::OK, "{endpoint}");
                let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 2 * 1024 * 1024).await.unwrap()).unwrap();
                if endpoint.ends_with("/me") {
                    assert_eq!(body["username"], "owner");
                    assert_eq!(body["id"], 4);
                }
            }
            assert_eq!(sqlx::query_scalar::<_,String>("SELECT value FROM settings WHERE key='oobe_pending'")
                .fetch_one(&db).await.unwrap(), "true");
            drop(app);
            db.close().await;
        }
        let copies=std::fs::read_dir(dir.join("migration-backups")).unwrap()
            .map(|entry|entry.unwrap().path()).collect::<Vec<_>>();
        assert_eq!(copies.len(),1);
        let copy=SqlitePoolOptions::new().connect_with(SqliteConnectOptions::new().filename(&copies[0])
            .read_only(true)).await.unwrap();
        assert_eq!(sqlx::query_scalar::<_,String>("SELECT username FROM installer_seed_users")
            .fetch_one(&copy).await.unwrap(),"owner");
        copy.close().await;
        remove_test_dir(&dir).await;
    }
}
