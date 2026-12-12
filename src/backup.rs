//! A snapshot requires exclusive ownership or the online maintenance guard.
use crate::store::Store;
use anyhow::{Context, Result, ensure};
use cap_std::fs::Dir;
use std::fs;
use std::{collections::BTreeMap, io::Write, path::Path};
type Manifest = BTreeMap<String, String>;
const DIRECTORIES: [&str; 3] = ["artifacts", "credentials", "receipts"];
const MANIFEST_LIMIT: u64 = 128 * 1024 * 1024;

fn checksum(path: &Path) -> Result<String> {
    ensure!(path.symlink_metadata()?.is_file(), "Unsafe snapshot entry");
    Ok(blake3::Hasher::new()
        .update_reader(fs::File::open(path)?)?
        .finalize()
        .to_hex()
        .to_string())
}

fn directory(path: &Path) -> Result<Dir> {
    ensure!(path.symlink_metadata()?.is_dir(), "Unsafe directory");
    Ok(Dir::open_ambient_dir(path, cap_std::ambient_authority())?)
}

fn valid(name: &str) -> bool {
    if name == "relay.db" {
        return true;
    }
    let Some((folder, id)) = name.split_once('/') else {
        return false;
    };
    match folder {
        "artifacts" => uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id),
        "credentials" | "receipts" => {
            (1..=64).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }
        _ => false,
    }
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
fn stage(path: &Path) -> Result<tempfile::TempDir> {
    ensure!(
        path.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "Choose a new target directory"
    );
    let stage = tempfile::tempdir_in(parent(path))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o700))?;
    }
    for dir in DIRECTORIES {
        fs::create_dir(stage.path().join(dir))?;
    }
    Ok(stage)
}
fn publish(stage: tempfile::TempDir, to: &Path) -> Result<()> {
    for dir in DIRECTORIES {
        fs::File::open(stage.path().join(dir))?.sync_all()?;
    }
    fs::File::open(stage.path().join("relay.db"))?.sync_all()?;
    fs::File::open(stage.path())?.sync_all()?;
    ensure!(
        to.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "Target exists"
    );
    fs::rename(stage.path(), to)?;
    // The old staging name is no longer ours to clean up.
    let _ = stage.keep();
    fs::File::open(parent(to))?.sync_all()?;
    Ok(())
}
fn copy(from: &Dir, to: &Path, name: &str, expected: Option<&str>) -> Result<String> {
    ensure!(valid(name), "Bad snapshot path");
    if let Some((d, _)) = name.split_once('/') {
        ensure!(
            from.symlink_metadata(d)?.is_dir(),
            "Unsafe snapshot directory"
        );
    }
    ensure!(
        from.symlink_metadata(name)?.is_file(),
        "Unsafe snapshot file"
    );
    let mut src = from.open(name)?;
    let path = to.join(name);
    let mut dest = fs::File::create_new(&path)?;
    std::io::copy(&mut src, &mut dest)?;
    dest.sync_all()?;
    drop(dest);
    let hash = checksum(&path)?;
    let original = match expected {
        Some(h) => h.to_owned(),
        None => blake3::Hasher::new()
            .update_reader(from.open(name)?)?
            .finalize()
            .to_hex()
            .to_string(),
    };
    ensure!(hash == original, "Snapshot checksum mismatch for {name}");
    Ok(hash)
}
async fn artifacts(s: &Store) -> Result<Manifest> {
    let mut files = Manifest::new();
    for (id, h) in sqlx::query_as::<_, (String, String)>("SELECT id,checksum FROM retained")
        .fetch_all(&s.db)
        .await?
    {
        let name = format!("artifacts/{id}");
        ensure!(valid(&name), "Invalid artifact ID");
        files.insert(name, h);
    }
    Ok(files)
}
pub async fn create(s: &Store, to: &Path) -> Result<()> {
    let stage = stage(to)?;
    let db = stage.path().join("relay.db");
    sqlx::query("VACUUM INTO ?")
        .bind(db.to_str().context("Invalid path")?)
        .execute(&s.db)
        .await?;
    let mut m = artifacts(s).await?;
    let dir = directory(&s.root)?;
    for (name, hash) in &m {
        copy(&dir, stage.path(), name, Some(hash))?;
    }
    for d in ["credentials", "receipts"] {
        ensure!(dir.symlink_metadata(d)?.is_dir(), "Unsafe state directory");
        for item in dir.read_dir(d)? {
            let leaf = item?
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("Invalid filename"))?;
            // Unpublished NamedTempFile remnants have no effect on delivery state.
            if leaf.starts_with(".tmp") {
                continue;
            }
            let name = format!("{d}/{leaf}");
            let hash = copy(&dir, stage.path(), &name, None)?;
            m.insert(name, hash);
        }
    }
    m.insert("relay.db".into(), checksum(&db)?);
    let encoded = serde_json::to_vec_pretty(&m)?;
    ensure!(
        encoded.len() as u64 <= MANIFEST_LIMIT,
        "Backup manifest exceeds supported size"
    );
    let mut file = fs::File::create_new(stage.path().join("manifest.json"))?;
    file.write_all(&encoded)?;
    file.sync_all()?;
    drop(file);
    publish(stage, to)
}
pub async fn restore(from: &Path, to: &Path) -> Result<()> {
    let dir = directory(from)?;
    let meta = dir.symlink_metadata("manifest.json")?;
    ensure!(
        meta.is_file() && meta.len() <= MANIFEST_LIMIT,
        "Invalid backup manifest"
    );
    let m: Manifest = serde_json::from_reader(std::io::BufReader::new(dir.open("manifest.json")?))?;
    ensure!(m.contains_key("relay.db"), "No database");
    let stage = stage(to)?;
    for d in DIRECTORIES {
        match dir.symlink_metadata(d) {
            Ok(meta) => ensure!(meta.is_dir(), "Unsafe snapshot directory"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && d != "artifacts" => continue,
            Err(e) => return Err(e.into()),
        }
        for item in dir.read_dir(d)? {
            let name = format!("{d}/{}", item?.file_name().to_string_lossy());
            ensure!(m.contains_key(&name), "Unlisted snapshot entry");
        }
    }
    for (name, hash) in &m {
        copy(&dir, stage.path(), name, Some(hash))?;
    }
    let s = Store::open(stage.path().into()).await?;
    ensure!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_one(&s.db)
            .await?
            == "ok",
        "Invalid database"
    );
    ensure!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_optional(&s.db)
            .await?
            .is_none(),
        "Broken references"
    );
    let files = artifacts(&s).await?;
    ensure!(
        m.iter()
            .filter(|(k, _)| k.starts_with("artifacts/"))
            .eq(files.iter()),
        "Inconsistent artifact inventory"
    );
    sqlx::query("DELETE FROM sessions").execute(&s.db).await?;
    sqlx::query("DELETE FROM hooks").execute(&s.db).await?;
    s.db.close().await;
    publish(stage, to)
}

/// Only published UUID directories are visible. Never accept a client path.
pub async fn inventory(s: &Store) -> Result<serde_json::Value> {
    let mut list = Vec::new();
    let mut files = tokio::fs::read_dir(s.root.join("backups")).await?;
    while let Some(file) = files.next_entry().await? {
        let name = file.file_name().to_string_lossy().to_string();
        if uuid::Uuid::parse_str(&name).is_err() || !file.file_type().await?.is_dir() {
            continue;
        }
        let created = file
            .metadata()
            .await?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        list.push((created, name));
    }
    list.sort_unstable_by(|a, b| b.cmp(a));
    Ok(serde_json::Value::Array(
        list.into_iter()
            .map(|(created, id)| serde_json::json!({"id":id,"created":created}))
            .collect(),
    ))
}

pub async fn online(s: &Store, source: Option<&str>) -> Result<serde_json::Value> {
    let guard = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        s.maintenance.clone().write_owned(),
    )
    .await
    .context("Wait for active work to finish before starting maintenance")?;
    let snapshot = source.map(uuid::Uuid::parse_str).transpose()?;
    let id = uuid::Uuid::new_v4().to_string();
    let store = s.clone();
    let runtime = tokio::runtime::Handle::current();
    // Keep ownership even if the HTTP caller disconnects during a large copy.
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        runtime.block_on(async move {
            let bytes: i64 = sqlx::query_scalar("SELECT bytes FROM storage_totals")
                .fetch_one(&store.db)
                .await?;
            ensure!(
                fs2::available_space(&store.root)? > bytes as u64 + 64 * 1024 * 1024,
                "Insufficient free space"
            );
            if let Some(key) = snapshot {
                restore(
                    &store.root.join("backups").join(key.to_string()),
                    &store.root.join("recoveries").join(&id),
                )
                .await?;
            } else {
                create(&store, &store.root.join("backups").join(&id)).await?;
            }
            Ok(serde_json::json!({"id":id}))
        })
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn snapshot_roundtrip_and_tamper_detection() -> Result<()> {
        let root = tempfile::tempdir()?;
        let s = Store::open(root.path().join("live")).await?;
        fs::write(s.root.join("credentials/acct-7"), b"synthetic ciphertext")?;
        fs::write(s.root.join("receipts/pending"), b"")?;
        fs::write(s.root.join("receipts/sent"), b"HTTP 201")?;
        let backup = root.path().join("backup");
        let restored = root.path().join("restored");
        create(&s, &backup).await?;
        assert!(create(&s, &backup).await.is_err());
        restore(&backup, &restored).await?;
        assert!(restore(&backup, &restored).await.is_err());
        for key in ["credentials/acct-7", "receipts/pending", "receipts/sent"] {
            assert_eq!(fs::read(s.root.join(key))?, fs::read(restored.join(key))?);
        }
        let other = root.path().join("other");
        fs::write(backup.join("receipts/pending"), b"forged")?;
        assert!(restore(&backup, &other).await.is_err());
        assert!(!other.exists());
        fs::write(backup.join("receipts/pending"), b"")?;
        fs::remove_file(backup.join("credentials/acct-7"))?;
        assert!(restore(&backup, &other).await.is_err());
        assert!(!other.exists());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                s.root.join("credentials/acct-7"),
                backup.join("credentials/acct-7"),
            )?;
            assert!(restore(&backup, &other).await.is_err());
            assert!(!other.exists());
        }
        Ok(())
    }
    #[test]
    fn reject_paths() {
        for key in [
            "../relay.db",
            "receipts/..",
            "credentials/../foo",
            "credentials/",
            "credentials/x/y",
            "receipts/a\\b",
            "/relay.db",
            "artifacts/abc",
        ] {
            assert!(!valid(key))
        }
    }
}
