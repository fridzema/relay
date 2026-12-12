mod checkpoints;
mod retention;
use crate::engine::Workflow;
use anyhow::{Context, Result, ensure};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqliteSynchronous},
};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    sync::Semaphore,
};
use uuid::Uuid;
mod remote;
mod source;
mod worker;

#[derive(Clone)]
pub struct Store {
    pub db: SqlitePool,
    pub root: PathBuf,
    pub(crate) maintenance: Arc<tokio::sync::RwLock<()>>,
    slots: Arc<Semaphore>,
    quota: i64,
    workers: usize,
    poll: Duration,
    cancellations: Arc<tokio::sync::Notify>,
}

fn id() -> String {
    Uuid::new_v4().to_string()
}
fn limit(name: &str, default: i64, max: i64) -> Result<i64> {
    let n = std::env::var(name)
        .map_or(Ok(default), |v| v.parse::<i64>())
        .with_context(|| name.to_owned())?;
    ensure!((1..=max).contains(&n), "invalid {name}");
    Ok(n)
}
impl Store {
    pub async fn open(root: PathBuf) -> Result<Self> {
        let quota = limit("RELAY_QUOTA_BYTES", 100 * 1024 * 1024 * 1024, i64::MAX)?;
        let workers = limit("RELAY_WORKERS", 4, 64)? as usize;
        let poll = Duration::from_secs(limit("RELAY_POLL_SECONDS", 2, 86400)? as u64);
        for dir in [
            "artifacts",
            "inbox",
            "outbox",
            "tmp",
            "credentials",
            "receipts",
            "backups",
            "recoveries",
        ] {
            let p = root.join(dir);
            fs::create_dir_all(&p).await?;
            ensure!(
                fs::symlink_metadata(p).await?.is_dir(),
                "unsafe data directory"
            );
        }
        let db = SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(root.join("relay.db"))
                .create_if_missing(true)
                .foreign_keys(true)
                .busy_timeout(Duration::from_secs(10))
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Full),
        )
        .await?;
        sqlx::migrate!().run(&db).await?;
        let store = Self {
            maintenance: Arc::default(),
            db,
            root,
            quota,
            workers,
            poll,
            cancellations: Arc::default(),
            slots: Arc::new(Semaphore::new(8)),
        };
        store.finish_removals().await?;
        store.reconcile().await?;
        Ok(store)
    }
    // Requires process-exclusive data directory. Never delete an unreferenced
    // published object automatically. A database may need restoring first.
    async fn reconcile(&self) -> Result<()> {
        let directory = self.root.join("artifacts");
        let mut files = fs::read_dir(&directory).await?;
        let mut batch = Vec::with_capacity(1024);
        loop {
            let item = files.next_entry().await?;
            let finished = item.is_none();
            if let Some(entry) = item {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if name.starts_with(".stage-") && entry.file_type().await?.is_file() {
                    fs::remove_file(entry.path()).await?;
                } else if Uuid::parse_str(name).is_ok() {
                    ensure!(entry.file_type().await?.is_file(), "unsafe artifact path");
                    batch.push(name.to_owned());
                }
            }
            if batch.len() == 1024 || finished {
                let unknown = sqlx::query_scalar::<_, String>(
                    "SELECT value FROM json_each(?) WHERE value NOT IN (SELECT id FROM artifacts)",
                )
                .bind(serde_json::to_string(&batch)?)
                .fetch_all(&self.db)
                .await?;
                for name in unknown {
                    tracing::warn!(artifact = name, "unregistered artifact retained");
                }
                batch.clear();
            }
            if finished {
                break;
            }
        }
        let mut cursor = 0i64;
        loop {
            let rows = sqlx::query_as::<_, (i64, String, i64)>(
                "SELECT rowid,id,size FROM artifacts WHERE id NOT IN (SELECT artifact FROM expired) AND rowid>? ORDER BY rowid LIMIT 1024",
            )
            .bind(cursor)
            .fetch_all(&self.db)
            .await?;
            let Some(last) = rows.last() else { break };
            cursor = last.0;
            let dir = directory.clone();
            tokio::task::spawn_blocking(move || -> Result<()> {
                for (_, id, size) in rows {
                    ensure!(Uuid::parse_str(&id).is_ok(), "invalid artifact identifier");
                    if !dir
                        .join(&id)
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_file() && m.len() == size as u64)
                    {
                        tracing::error!(
                            artifact = id,
                            "missing or damaged artifact, restore from backup"
                        );
                    }
                }
                Ok(())
            })
            .await??;
        }
        Ok(())
    }
    pub async fn ingest(
        &self,
        workflow: &str,
        name: &str,
        reader: impl AsyncRead + Unpin,
        key: Option<String>,
    ) -> Result<String> {
        let key = key.map(|s| format!("upload:{s}"));
        self.accept(workflow, name, reader, key, None).await
    }
    async fn stage(
        &self,
        mut reader: impl AsyncRead + Unpin,
    ) -> Result<(tempfile::TempPath, i64, String)> {
        let dir = self.root.join("artifacts");
        let (file, temp) = tempfile::Builder::new()
            .prefix(".stage-")
            .tempfile_in(&dir)?
            .into_parts();
        let mut writer = fs::File::from_std(file);
        let mut buf = vec![0; 256 * 1024];
        let mut size = 0i64;
        let mut hasher = blake3::Hasher::new();
        let mut space = 0;
        loop {
            let n = reader.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            size = size.checked_add(n as i64).context("oversized file")?;
            ensure!(size <= self.quota, "file exceeds quota");
            if space < n as u64 {
                space = fs2::available_space(&dir)?
                    .saturating_sub(32 * 1024 * 1024)
                    .min(16 * 1024 * 1024);
            }
            ensure!(space >= n as u64, "insufficient disk space");
            space -= n as u64;
            hasher.update(&buf[..n]);
            writer.write_all(&buf[..n]).await?;
        }
        writer.flush().await?;
        writer.sync_all().await?;
        drop(writer);
        let hash = hasher.finalize().to_hex().to_string();
        Ok((temp, size, hash))
    }
    async fn accept(
        &self,
        workflow: &str,
        name: &str,
        reader: impl AsyncRead + Unpin,
        key: Option<String>,
        source: Option<source::Snapshot>,
    ) -> Result<String> {
        let _active = self.maintenance.try_read().context("Backup in progress")?;
        let _permit = self
            .slots
            .try_acquire()
            .context("upload capacity reached")?;
        ensure!(
            !name.is_empty()
                && !name.starts_with('.')
                && name.len() <= 240
                && !name.contains(['/', '\\', ':'])
                && !name.chars().any(char::is_control),
            "unsafe filename"
        );
        ensure!(key.as_ref().is_none_or(|k| k.len() <= 512), "invalid key");
        let version: i64 = sqlx::query_scalar(
            "SELECT published FROM workflows WHERE id=? AND published IS NOT NULL AND paused=0",
        )
        .bind(workflow)
        .fetch_one(&self.db)
        .await
        .context("no active published workflow")?;
        ensure!(
            source.as_ref().is_none_or(|s| s.version == version),
            "workflow version changed"
        );
        let dir = self.root.join("artifacts");
        let artifact = id();
        let job = id();
        let (temp, size, hash) = self.stage(reader).await?;
        let origin = if let Some(s) = source {
            ensure!(
                s.remote_hash.as_ref().is_none_or(|h| *h == hash),
                "managed remote input changed"
            );
            tokio::task::spawn_blocking(move || -> Result<String> {
                ensure!(s.stable(size as u64)?, "source changed during ingestion");
                Ok(s.folder)
            })
            .await??
        } else {
            "upload".into()
        };
        let mime = mime_guess::from_path(name)
            .first_or_octet_stream()
            .to_string();
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(k) = key.as_ref() {
            let prior = sqlx::query_as::<_, (String, String, String)>(
                "SELECT j.id,a.checksum,a.name FROM source_events s
                 JOIN jobs j ON s.job=j.id JOIN artifacts a ON a.id=j.artifact
                 WHERE s.workflow=? AND s.key=?",
            )
            .bind(workflow)
            .bind(k)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((existing, prior, prior_name)) = prior {
                ensure!(
                    prior == hash && prior_name == name,
                    "idempotency key conflict"
                );
                return Ok(existing);
            }
        }
        let used: i64 = sqlx::query_scalar("SELECT bytes FROM storage_totals WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
        ensure!(size <= self.quota - used, "storage quota reached");
        let queued: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE status IN ('queued','retry_scheduled')",
        )
        .fetch_one(&mut *tx)
        .await?;
        ensure!(queued < 10000, "queue full");
        sqlx::query("INSERT INTO artifacts(id,name,size,mime,checksum,source) VALUES(?,?,?,?,?,?)")
            .bind(&artifact)
            .bind(name)
            .bind(size)
            .bind(mime)
            .bind(hash)
            .bind(origin)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO jobs(id,workflow,version,artifact,status) VALUES(?,?,?,?,'queued')",
        )
        .bind(&job)
        .bind(workflow)
        .bind(version)
        .bind(&artifact)
        .execute(&mut *tx)
        .await?;
        if let Some(k) = key {
            sqlx::query("INSERT INTO source_events(workflow,key,job) VALUES(?,?,?)")
                .bind(workflow)
                .bind(k)
                .bind(&job)
                .execute(&mut *tx)
                .await?;
        }
        temp.persist_noclobber(dir.join(artifact))?;
        #[cfg(unix)]
        fs::File::open(dir).await?.sync_all().await?;
        tx.commit().await?;
        tracing::info!(%job,size,"accepted");
        Ok(job)
    }
}
