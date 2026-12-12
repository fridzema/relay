//! Read-only remote pickup. A regular hotfolder handles ingestion once the
//! downloaded bytes have been published and entered into the inventory.
use super::*;
use crate::engine::remotes;
use cap_std::fs::{Dir, OpenOptions};
use std::process::Stdio;
use tokio::process::Command;

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Entry {
    path: String,
    size: i64,
    mod_time: String,
}
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 240
        && !s.starts_with('.')
        && !s.contains(['/', '\\', ':'])
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn launch(mut cmd: Command, args: &[&str]) -> Result<tokio::process::Child> {
    Ok(cmd
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?)
}
async fn list(cmd: Command, remote: &str, age: &str) -> Result<Vec<Entry>> {
    const MAX: u64 = 4 * 1024 * 1024;
    let mut child = launch(
        cmd,
        &[
            "lsjson",
            "--files-only",
            "--max-depth=1",
            "--min-age",
            age,
            "--",
            remote,
        ],
    )?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .context("missing listing")?
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() as u64 <= MAX, "remote listing exceeds limit");
    ensure!(child.wait().await?.success(), "remote listing failed");
    let mut files: Vec<Entry> = serde_json::from_slice(&bytes).context("invalid remote listing")?;
    ensure!(files.len() <= 10000, "too many remote objects");
    files.sort_by_key(|f| f.path.ends_with(".ready"));
    Ok(files)
}

struct Stage<'a>(&'a Dir, String);
impl Drop for Stage<'_> {
    fn drop(&mut self) {
        let _ = self.0.remove_file(&self.1);
    }
}

async fn download(
    cmd: Command,
    remote: &str,
    dir: &Dir,
    file: &Entry,
    existing: Option<&str>,
) -> Result<String> {
    let tmp = Stage(dir, format!(".relay-{}", id()));
    let mut dest = fs::File::from_std(
        dir.open_with(&tmp.1, OpenOptions::new().write(true).create_new(true))?
            .into_std(),
    );
    let address = format!("{}/{}", remote.trim_end_matches('/'), file.path);
    let mut child = launch(cmd, &["cat", "--retries", "1", "--", &address])?;
    let mut reader = child.stdout.take().context("missing transfer stream")?;
    let mut remaining = file.size;
    let mut digest = blake3::Hasher::new();
    let mut buffer = vec![0; 128 * 1024];
    loop {
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        remaining -= n as i64;
        ensure!(remaining >= 0, "remote object larger than advertised");
        digest.update(&buffer[..n]);
        dest.write_all(&buffer[..n]).await?;
    }
    ensure!(
        child.wait().await?.success() && remaining == 0,
        "remote transfer failed"
    );
    dest.flush().await?;
    dest.sync_all().await?;
    drop(dest);
    let hash = digest.finalize().to_hex().to_string();
    ensure!(existing.is_none_or(|h| h == hash), "remote content changed");
    let mut check = fs::File::from_std(dir.open(&tmp.1)?.into_std());
    let mut verified = blake3::Hasher::new();
    loop {
        let n = check.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        verified.update(&buffer[..n]);
    }
    ensure!(
        digest.finalize() == verified.finalize(),
        "staging checksum mismatch"
    );
    if let Err(e) = dir.hard_link(&tmp.1, dir, &file.path) {
        // Recover a crash between publication and the inventory commit only
        // after confirming that the existing regular file has identical bytes.
        ensure!(
            e.kind() == std::io::ErrorKind::AlreadyExists
                && dir.symlink_metadata(&file.path)?.is_file(),
            "remote landing collision"
        );
        let prior = dir.open(&file.path)?;
        let saved = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
            Ok(blake3::Hasher::new().update_reader(prior)?.finalize())
        })
        .await??;
        ensure!(saved == digest.finalize(), "remote landing collision");
    }
    drop(tmp);
    dir.open(".")?.sync_all()?;
    Ok(hash)
}

impl Store {
    pub(super) async fn remote_scan(&self) {
        let targets = remotes::imports();
        loop {
            for (folder, path) in &targets {
                let active = sqlx::query(
                    "SELECT 1 FROM workflows w JOIN versions v ON v.workflow=w.id
                     AND v.version=w.published WHERE w.paused=0
                     AND json_extract(v.definition,'$.source')=? LIMIT 1",
                )
                .bind(folder)
                .fetch_optional(&self.db)
                .await;
                match active {
                    Ok(None) => continue,
                    Err(_) => {
                        tracing::error!("failed to check active remote workflows");
                        continue;
                    }
                    Ok(Some(_)) => {}
                }
                let healthy = self
                    .sync_remote(folder, path, "10s", remotes::command)
                    .await
                    .is_ok();
                if !healthy {
                    tracing::warn!(%folder,"remote pickup incomplete; check connectivity, object names, collisions and free space");
                }
                let saved = sqlx::query(
                    "INSERT INTO remote_checks(folder,healthy) VALUES(?,?)
                     ON CONFLICT(folder) DO UPDATE SET healthy=excluded.healthy,updated=unixepoch()",
                ).bind(folder).bind(healthy).execute(&self.db).await;
                if saved.is_err() {
                    tracing::error!("cannot record remote health");
                }
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }
    async fn sync_remote(
        &self,
        folder: &str,
        remote: &str,
        age: &str,
        command: impl Fn() -> Command,
    ) -> Result<()> {
        ensure!(
            !folder.is_empty()
                && folder.len() <= 128
                && folder
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
            "invalid pickup folder"
        );
        let root = self.root.join("inbox");
        let inbox = Dir::open_ambient_dir(&root, cap_std::ambient_authority())?;
        if let Err(e) = inbox.create_dir(folder)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        ensure!(
            inbox.symlink_metadata(folder)?.is_dir(),
            "unsafe pickup folder"
        );
        let dir = inbox.open_dir(folder)?;
        let files =
            tokio::time::timeout(Duration::from_secs(90), list(command(), remote, age)).await??;
        let mut failed = false;
        for file in files {
            if file.path.starts_with('.')
                || [".part", ".tmp", ".crdownload"]
                    .iter()
                    .any(|ext| file.path.ends_with(ext))
            {
                continue;
            }
            if !safe_name(&file.path) || file.size < 0 || file.size > self.quota {
                failed = true;
                continue;
            }
            let signature =
                blake3::hash(format!("{remote}\0{}\0{}", file.size, file.mod_time).as_bytes())
                    .to_hex()
                    .to_string();
            let prior = sqlx::query_as::<_, (String, String)>(
                "SELECT signature,checksum FROM remote_imports WHERE folder=? AND name=?",
            )
            .bind(folder)
            .bind(&file.path)
            .fetch_optional(&self.db)
            .await?;
            if let Some((old, _)) = &prior {
                if *old != signature {
                    failed = true;
                    continue;
                }
                if let Ok(meta) = dir.symlink_metadata(&file.path) {
                    if !meta.is_file() || meta.len() != file.size as u64 {
                        failed = true;
                    }
                    continue;
                }
            }
            let available = fs2::available_space(root.join(folder))?;
            ensure!(
                available.saturating_sub(64 * 1024 * 1024) >= file.size as u64,
                "insufficient landing space"
            );
            let existing = prior.as_ref().map(|(_, hash)| hash.as_str());
            let result = tokio::time::timeout(
                Duration::from_secs(1800),
                download(command(), remote, &dir, &file, existing),
            )
            .await;
            let Ok(Ok(hash)) = result else {
                failed = true;
                continue;
            };
            if prior.is_none() {
                sqlx::query(
                    "INSERT INTO remote_imports(folder,name,signature,checksum) VALUES(?,?,?,?)",
                )
                .bind(folder)
                .bind(file.path)
                .bind(signature)
                .bind(hash)
                .execute(&self.db)
                .await?;
            }
        }
        ensure!(!failed, "one or more remote objects rejected");
        Ok(())
    }
}

#[test]
fn rejects_unsafe_remote_names() {
    for s in [
        "../path",
        "a/b",
        "a\\b",
        "other:bucket",
        "a\0b",
        ".hidden",
        "",
    ] {
        assert!(!safe_name(s));
    }
    assert!(safe_name("sales-2026.csv"));
}

#[tokio::test]
async fn read_only_rclone_pickup() -> Result<()> {
    if !std::path::Path::new("/usr/bin/rclone").is_file() {
        assert!(
            list(remotes::command(), ":local:/nonexistent", "0s")
                .await
                .is_err()
        );
        return Ok(());
    }
    let root = tempfile::tempdir()?;
    let remote = root.path().join("remote");
    fs::create_dir(&remote).await?;
    let source = remote.join("sales-2026.csv");
    fs::write(&source, b"abc").await?;
    fs::write(remote.join("ignore.part"), b"x").await?;
    let s = Store::open(root.path().join("data")).await?;
    let address = format!(":local:{}", remote.display());
    let sync = || s.sync_remote("feed", &address, "0s", remotes::command);
    sync().await?;
    let local = s.root.join("inbox/feed/sales-2026.csv");
    assert_eq!(fs::read(&local).await?, b"abc");
    assert!(!s.root.join("inbox/feed/ignore.part").exists());
    assert_eq!(fs::read(&source).await?, b"abc");
    sync().await?;
    fs::remove_file(&local).await?;
    sync().await?;
    assert_eq!(fs::read(&local).await?, b"abc");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM remote_imports")
            .fetch_one(&s.db)
            .await?,
        1
    );
    fs::write(&source, b"new content").await?;
    assert!(sync().await.is_err());
    assert_eq!(fs::read(&local).await?, b"abc");
    assert_eq!(fs::read(&source).await?, b"new content");
    Ok(())
}
