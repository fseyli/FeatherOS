//! Record an independently readable copy before changing a populated schema.
use super::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use anyhow::ensure;
use rand_core::RngCore;
use std::path::Path;

pub(super) async fn before_migration(
    pool: &SqlitePool,
    dir: &Path,
    latest: i64,
) -> anyhow::Result<()> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_schema
        WHERE type='table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(pool)
    .await?;
    if tables.is_empty() {
        return Ok(());
    }
    let current: i64 = if tables.iter().any(|name| name == "_sqlx_migrations") {
        sqlx::query_scalar("SELECT COALESCE(MAX(version),0) FROM _sqlx_migrations WHERE success=1")
            .fetch_one(pool)
            .await?
    } else {
        0
    };
    ensure!(
        current <= latest,
        "Database is newer than this server. Recover a compatible checkpoint."
    );
    if current == latest {
        return Ok(());
    }
    let bytes: i64 =
        sqlx::query_scalar("SELECT page_count*page_size FROM pragma_page_count,pragma_page_size")
            .fetch_one(pool)
            .await?;
    feather_core::durable::reserve(dir, bytes as u64)?;
    let folder = dir.join("migration-backups");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if !folder.try_exists()? {
        builder.create(&folder)?;
    }
    ensure!(
        folder.is_dir() && !folder.is_symlink(),
        "Invalid migration checkpoint folder"
    );
    let name = format!(
        "schema-{current}-to-{latest}-{}",
        rand_core::OsRng.next_u64()
    );
    let temp = folder.join(format!("{name}.partial"));
    let dest = folder.join(format!("{name}.sqlite"));
    sqlx::query("VACUUM INTO ?")
        .bind(
            temp.to_str()
                .ok_or_else(|| anyhow::anyhow!("Invalid data directory"))?,
        )
        .execute(pool)
        .await?;
    let copy = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(&temp).read_only(true))
        .await?;
    let check: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&copy)
        .await?;
    let schema = "SELECT name,sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY name";
    let live: Vec<(String, String)> = sqlx::query_as(schema).fetch_all(pool).await?;
    let saved: Vec<(String, String)> = sqlx::query_as(schema).fetch_all(&copy).await?;
    copy.close().await;
    ensure!(
        check == ["ok"] && live == saved,
        "Migration backup verification failed"
    );
    std::fs::File::options()
        .read(true)
        .write(true)
        .open(&temp)?
        .sync_all()?;
    std::fs::rename(temp, dest)?;
    feather_core::durable::sync_dir(&folder).await?;
    feather_core::durable::sync_dir(dir).await?;
    Ok(())
}
