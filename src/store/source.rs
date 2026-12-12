use super::*;
use crate::engine::Watch;
use cap_std::fs::Dir;
use globset::{Glob, GlobMatcher};
use notify::{RecursiveMode, Watcher};
use std::{
    collections::HashMap,
    path::Path,
    time::{Instant, SystemTime},
};

pub(super) struct Snapshot {
    pub folder: String,
    pub remote_hash: Option<String>,
    pub version: i64,
    dir: Arc<Dir>,
    relative: PathBuf,
    modified: SystemTime,
    size: u64,
}
impl Snapshot {
    pub fn stable(&self, size: u64) -> Result<bool> {
        let m = self.dir.symlink_metadata(&self.relative)?;
        Ok(m.is_file()
            && self.size == size
            && m.len() == size
            && m.modified()?.into_std() == self.modified)
    }
    fn key(&self, workflow: &str) -> String {
        if let Some(digest) = &self.remote_hash {
            let signature = format!(
                "{workflow}\0{}\0{}\0{digest}",
                self.folder,
                self.relative.to_string_lossy()
            );
            return format!("remote:{}", blake3::hash(signature.as_bytes()).to_hex());
        }
        let epoch = SystemTime::UNIX_EPOCH;
        let nanos = self
            .modified
            .duration_since(epoch)
            .map(|n| n.as_nanos() as i128)
            .unwrap_or_else(|e| -(e.duration().as_nanos() as i128));
        let signature = format!(
            "{workflow}\0{}\0{}\0{nanos}\0{}",
            self.folder,
            self.relative.to_string_lossy(),
            self.size
        );
        format!("folder:{}", blake3::hash(signature.as_bytes()).to_hex())
    }
}
fn pattern(p: &Option<String>) -> Result<Option<GlobMatcher>> {
    Ok(p.as_ref()
        .map(|s| Glob::new(s))
        .transpose()?
        .map(|g| g.compile_matcher()))
}
fn discover(root: PathBuf, folder: String, version: i64, watch: Watch) -> Result<Vec<Snapshot>> {
    ensure!(
        !folder.is_empty() && !folder.starts_with('.') && !folder.contains(['/', '\\', ':']),
        "invalid source path"
    );
    let inbox = Dir::open_ambient_dir(root.join("inbox"), cap_std::ambient_authority())?;
    if let Err(e) = inbox.create_dir(&folder)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    ensure!(inbox.symlink_metadata(&folder)?.is_dir(), "unsafe source");
    let dir = Arc::new(inbox.open_dir(&folder)?);
    let include = pattern(&watch.include)?;
    let exclude = pattern(&watch.exclude)?;
    let mut stack = vec![PathBuf::from(".")];
    let mut found = vec![];
    let mut count = 0;
    while let Some(path) = stack.pop() {
        for entry in dir.read_dir(&path)? {
            count += 1;
            ensure!(count <= 100_000, "source directory too large");
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let relative = path.join(&name);
            let m = dir.symlink_metadata(&relative)?;
            if m.is_dir() && watch.recursive && relative.components().count() < 32 {
                stack.push(relative);
                continue;
            }
            if !m.is_file()
                || [".part", ".tmp", ".ready", ".crdownload"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
                || include.as_ref().is_some_and(|g| !g.is_match(&name))
                || exclude.as_ref().is_some_and(|g| g.is_match(&name))
                || watch.max_bytes.is_some_and(|max| m.len() > max)
                || (watch.ready_marker
                    && !dir
                        .symlink_metadata(path.join(format!("{name}.ready")))
                        .is_ok_and(|m| m.is_file()))
            {
                continue;
            }
            found.push(Snapshot {
                folder: folder.clone(),
                remote_hash: None,
                version,
                dir: dir.clone(),
                relative,
                modified: m.modified()?.into_std(),
                size: m.len(),
            });
        }
    }
    Ok(found)
}
struct Seen {
    since: Instant,
    done: bool,
    scan: u64,
}
impl Store {
    pub(super) async fn scan(&self) {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let _watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|e| !e.kind.is_access()) {
                let _ = sender.try_send(());
            }
        })
        .and_then(|mut w| {
            w.watch(&self.root.join("inbox"), RecursiveMode::Recursive)?;
            Ok(w)
        })
        .map_err(|e| tracing::warn!(%e,"filesystem notifications unavailable; polling continues"));
        let mut seen = HashMap::new();
        let mut scan = 0;
        loop {
            scan += 1;
            if let Err(e) = self.poll_sources(&mut seen, scan).await {
                tracing::error!(%e,"source reconciliation failed");
            }
            seen.retain(|_, s| s.scan == scan);
            tokio::time::sleep(Duration::from_millis(300)).await;
            tokio::select! {
                _ = tokio::time::sleep(self.poll) => {},
                Some(()) = receiver.recv() => {}
            }
        }
    }
    async fn poll_sources(&self, seen: &mut HashMap<String, Seen>, scan: u64) -> Result<()> {
        let rows=sqlx::query_as::<_,(String,i64,String)>("SELECT v.workflow,v.version,v.definition FROM workflows w JOIN versions v ON v.workflow=w.id AND v.version=w.published WHERE w.paused=0 AND json_extract(v.definition,'$.source') IS NOT NULL")
 .fetch_all(&self.db).await?;
        for (workflow, version, def) in rows {
            let status = match self.poll_one(&workflow, version, &def, seen, scan).await {
                Ok(()) => "healthy",
                Err(e) => {
                    tracing::warn!(%workflow,%e,"source unhealthy");
                    "error"
                }
            };
            sqlx::query("INSERT INTO sources(workflow,status,updated) VALUES(?,?,unixepoch()) ON CONFLICT(workflow) DO UPDATE SET status=excluded.status,updated=excluded.updated WHERE status<>excluded.status OR updated<unixepoch()-30")
 .bind(workflow).bind(status).execute(&self.db).await?;
        }
        Ok(())
    }
    async fn poll_one(
        &self,
        workflow: &str,
        version: i64,
        def: &str,
        seen: &mut HashMap<String, Seen>,
        scan: u64,
    ) -> Result<()> {
        let w: Workflow = serde_json::from_str(def)?;
        let folder = w.source.context("missing folder")?;
        let remote = crate::engine::remotes::imports()
            .iter()
            .any(|(label, _)| label == &folder);
        let health: Option<bool> =
            sqlx::query_scalar("SELECT healthy FROM remote_checks WHERE folder=?")
                .bind(&folder)
                .fetch_optional(&self.db)
                .await?;
        ensure!(
            health.is_none() || remote,
            "previously configured pickup missing"
        );
        let root = self.root.clone();
        let files =
            tokio::task::spawn_blocking(move || discover(root, folder, version, w.watch)).await??;
        let mut inventory = HashMap::new();
        if remote && let Some(first) = files.first() {
            let names = files
                .iter()
                .filter_map(|f| f.relative.file_name()?.to_str())
                .collect::<Vec<_>>();
            inventory.extend(sqlx::query_as::<_,(String,String)>(
                "SELECT name,checksum FROM remote_imports WHERE folder=? AND name IN (SELECT value FROM json_each(?))",
            ).bind(&first.folder).bind(serde_json::to_string(&names)?).fetch_all(&self.db).await?);
        }
        let mut failed = remote && health != Some(true);
        for mut file in files {
            if remote {
                let name = file
                    .relative
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("invalid filename")?;
                if file.relative != Path::new(".").join(name) {
                    continue;
                }
                file.remote_hash = inventory.remove(name);
                if file.remote_hash.is_none() {
                    continue;
                }
            }
            let key = file.key(workflow);
            let state = seen.entry(key.clone()).or_insert_with(|| Seen {
                since: Instant::now(),
                done: false,
                scan,
            });
            state.scan = scan;
            if state.done || state.since.elapsed() < Duration::from_secs(2) {
                continue;
            }
            if sqlx::query("SELECT 1 FROM source_events WHERE workflow=? AND key=?")
                .bind(workflow)
                .bind(&key)
                .fetch_optional(&self.db)
                .await?
                .is_some()
            {
                state.done = true;
                continue;
            }
            if let Err(e) = self.pickup(workflow, file, key).await {
                failed = true;
                tracing::warn!(%workflow,%e,"source file not accepted");
            } else {
                state.done = true;
            }
        }
        ensure!(!failed, "one or more files were not ingested");
        Ok(())
    }
    async fn pickup(&self, workflow: &str, file: Snapshot, key: String) -> Result<()> {
        let name = Path::new(&file.relative)
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid filename")?
            .to_owned();
        let (file, reader) = tokio::task::spawn_blocking(move || -> Result<_> {
            ensure!(file.stable(file.size)?, "source changed before ingestion");
            let reader = file.dir.open(&file.relative)?.into_std();
            ensure!(reader.metadata()?.is_file(), "unsafe file");
            Ok((file, fs::File::from_std(reader)))
        })
        .await??;
        self.accept(workflow, &name, reader, Some(key), Some(file))
            .await?;
        Ok(())
    }
}

#[test]
fn filters_markers_and_links() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let inbox = root.join("inbox/data/sub");
    std::fs::create_dir_all(&inbox)?;
    for file in [
        "doc.txt",
        "ignored.txt",
        "ignore.jpg",
        "doc.txt.ready",
        "ignored.txt.ready",
        "ignore.jpg.ready",
        "waiting.txt",
    ] {
        std::fs::write(inbox.join(file), b"text")?;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root, inbox.join("trap"))?;
        std::os::unix::fs::symlink(root, root.join("inbox/outside"))?;
        assert!(discover(root.into(), "outside".into(), 1, Watch::default()).is_err());
    }
    let watch = Watch {
        recursive: true,
        include: Some("*.txt".into()),
        exclude: Some("ignored*".into()),
        ready_marker: true,
        ..Default::default()
    };
    let files = discover(root.into(), "data".into(), 1, watch)?;
    assert_eq!(files.len(), 1);
    assert!(files[0].stable(4)?);
    std::fs::write(inbox.join("doc.txt"), b"changed")?;
    assert!(!files[0].stable(4)?);
    Ok(())
}

#[tokio::test]
async fn restart_deduplicates_per_workflow() -> Result<()> {
    let root = tempfile::tempdir()?;
    let s = Store::open(root.path().into()).await?;
    let w: Workflow = serde_json::from_value(
        serde_json::json!({"schema":1,"name":"Delivery","source":"feed","nodes":[{"id":"check","kind":"exists"}],"edges":[]}),
    )?;
    let publish = |s: Store, w: Workflow| async move {
        let data = crate::platform::save(&s, None, &w).await?;
        crate::platform::publish(&s, data["id"].as_str().unwrap()).await?;
        Ok::<_, anyhow::Error>(())
    };
    publish(s.clone(), w.clone()).await?;
    fs::create_dir(s.root.join("inbox/feed")).await?;
    fs::write(s.root.join("inbox/feed/two.txt"), b"automatic").await?;
    let poll = |s: Store| async move {
        let mut observations = HashMap::new();
        s.poll_sources(&mut observations, 1).await?;
        for item in observations.values_mut() {
            item.since -= Duration::from_secs(3);
        }
        s.poll_sources(&mut observations, 2).await?;
        Ok::<_, anyhow::Error>(
            sqlx::query_as::<_, (i64, i64)>("SELECT count(*),count(DISTINCT workflow) FROM jobs")
                .fetch_one(&s.db)
                .await?,
        )
    };
    assert_eq!(poll(s.clone()).await?, (1, 1));
    s.db.close().await;
    let s = Store::open(root.path().into()).await?;
    assert_eq!(poll(s.clone()).await?, (1, 1));
    publish(s.clone(), w).await?;
    assert_eq!(poll(s).await?, (2, 2));
    Ok(())
}
