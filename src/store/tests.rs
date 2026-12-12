use super::*;
use serde_json::json;
use tempfile::{TempDir, tempdir};
async fn install() -> Result<(TempDir, Store)> {
    let data = tempdir()?;
    let s = Store::open(data.path().into()).await?;
    let w: Workflow = serde_json::from_value(
        json!({"schema":1,"name":"Queue test","concurrency":1,"nodes":[{"id":"check","kind":"exists"}],"edges":[]}),
    )?;
    crate::platform::save(&s, None, &w).await?;
    let id: String = sqlx::query_scalar("SELECT id FROM workflows")
        .fetch_one(&s.db)
        .await?;
    sqlx::query("UPDATE workflows SET id='test' WHERE id=?")
        .bind(id)
        .execute(&s.db)
        .await?;
    crate::platform::publish(&s, "test").await?;
    Ok((data, s))
}
async fn status(s: &Store, id: &str) -> Result<String> {
    Ok(sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(id)
        .fetch_one(&s.db)
        .await?)
}

#[tokio::test]
async fn atomic_ingestion() -> Result<()> {
    let (_data, mut s) = install().await?;
    let upload = || {
        s.ingest(
            "test",
            "photo.jpg",
            &b"hello"[..],
            Some("client-key".into()),
        )
    };
    let (a, b) = tokio::join!(upload(), upload());
    assert_eq!(a?, b?);
    assert!(
        s.ingest(
            "test",
            "photo.jpg",
            &b"other"[..],
            Some("client-key".into())
        )
        .await
        .is_err()
    );
    for name in [
        "",
        "..",
        "../escape",
        "a/b",
        "a\\b",
        "c:aux",
        ".foo",
        "a\0b",
    ] {
        assert!(
            s.ingest("test", name, tokio::io::empty(), None)
                .await
                .is_err()
        );
    }
    s.quota = 6;
    assert!(
        s.ingest("test", "test.txt", &b"hi"[..], None)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_dir(s.root.join("artifacts"))?.count(), 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs")
            .fetch_one(&s.db)
            .await?,
        1
    );
    Ok(())
}
#[tokio::test]
async fn claims_are_fenced_and_versions_are_pinned() -> Result<()> {
    let (_data, s) = install().await?;
    let first = s.ingest("test", "a", tokio::io::empty(), None).await?;
    crate::platform::publish(&s, "test").await?;
    let second = s.ingest("test", "b", tokio::io::empty(), None).await?;
    let (a, b) = tokio::join!(s.claim(), s.claim());
    let (a, b) = (a?, b?);
    assert_ne!(a.is_some(), b.is_some());
    let stale = a.or(b).unwrap();
    assert_eq!(stale.version, 1);
    sqlx::query("UPDATE jobs SET lease=0")
        .execute(&s.db)
        .await?;
    s.recover(false).await?;
    let live = s.claim().await?.unwrap();
    assert_eq!(live.attempt, 2);
    assert_ne!(live.owner, stale.owner);
    let _ = s.process(stale, CancellationToken::new()).await;
    assert_eq!(status(&s, &first).await?, "running");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM job_steps")
            .fetch_one(&s.db)
            .await?,
        0
    );
    s.process(live, CancellationToken::new()).await?;
    assert_eq!(status(&s, &first).await?, "completed");
    assert!(s.action(&first, "cancel").await.is_err());
    assert_eq!(s.claim().await?.unwrap().version, 2);
    s.action(&second, "cancel").await?;
    assert_eq!(status(&s, &second).await?, "cancelled");
    Ok(())
}
#[tokio::test]
async fn interrupted_write_recovery_and_quarantine() -> Result<()> {
    let (data, s) = install().await?;
    let job = s.ingest("test", "file", tokio::io::empty(), None).await?;
    let claim = s.claim().await?.unwrap();
    let path = s.root.join("artifacts").join(claim.artifact);
    let staging = s.root.join("artifacts/.stage-aborted");
    fs::write(&staging, b"interrupted").await?;
    s.db.close().await;
    let s = Store::open(data.path().into()).await?;
    assert!(!staging.exists());
    s.recover(true).await?;
    assert_eq!(status(&s, &job).await?, "queued");
    fs::write(&path, b"damage").await?;
    s.process(s.claim().await?.unwrap(), CancellationToken::new())
        .await?;
    assert_eq!(status(&s, &job).await?, "quarantined");
    s.action(&job, "retry").await?;
    fs::remove_file(path).await?;
    s.process(s.claim().await?.unwrap(), CancellationToken::new())
        .await?;
    assert_eq!(status(&s, &job).await?, "retry_scheduled");
    assert!(s.claim().await?.is_none());
    Ok(())
}

#[tokio::test]
async fn hotfolder_to_outbox() -> Result<()> {
    let (_data, s) = install().await?;
    let w: Workflow = serde_json::from_value(
        json!({"schema":1,"name":"Hotfolder","source":"feed","nodes":[
 {"id":"validate","kind":"extension","config":{"extension":"txt"}},
 {"id":"write","kind":"deliver","config":{"folder":"output"}}
 ],"edges":[{"from":"validate","to":"write"}]}),
    )?;
    crate::platform::save(&s, Some("test"), &w).await?;
    crate::platform::publish(&s, "test").await?;
    let input = s.root.join("inbox/feed/test.txt");
    let output = s.root.join("outbox/output/test.txt");
    fs::create_dir_all(input.parent().unwrap()).await?;
    fs::write(&input, b"Relay").await?;
    let token = CancellationToken::new();
    let worker = s.clone();
    let stop = token.clone();
    let task = tokio::spawn(async move {
        worker.run(stop).await;
    });
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let count =
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs WHERE status='completed'")
                    .fetch_one(&s.db)
                    .await?;
            if count > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    token.cancel();
    task.await?;
    assert_eq!(fs::read(input).await?, fs::read(output).await?);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT bytes FROM storage_totals")
            .fetch_one(&s.db)
            .await?,
        5
    );
    Ok(())
}

#[tokio::test]
async fn upgrade_v2_preserves_existing_usage() -> Result<()> {
    let data = tempdir()?;
    let root = data.path();
    let db = SqlitePool::connect_with(
        SqliteConnectOptions::new()
            .filename(root.join("relay.db"))
            .create_if_missing(true),
    )
    .await?;
    let mut prior = sqlx::migrate!();
    prior.migrations.to_mut().retain(|m| m.version <= 2);
    prior.run(&db).await?;
    let artifact = id();
    let bytes = b"prior";
    fs::create_dir(root.join("artifacts")).await?;
    fs::write(root.join("artifacts").join(&artifact), bytes).await?;
    sqlx::query("INSERT INTO artifacts(id,name,size,mime,checksum,source) VALUES(?,'test',5,'text/plain',?,'upload')").bind(artifact).bind(blake3::hash(bytes).to_hex().to_string()).execute(&db).await?;
    db.close().await;
    let s = Store::open(root.into()).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT bytes FROM storage_totals")
            .fetch_one(&s.db)
            .await?,
        5
    );
    assert!(
        sqlx::query("UPDATE artifacts SET size=0")
            .execute(&s.db)
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn transformed_output_survives_backup_and_expires_with_job() -> Result<()> {
    let (_dir, s) = install().await?;
    let w: Workflow = serde_json::from_value(
        json!({"schema":1,"name":"Conversion","nodes":[{"id":"convert","kind":"csv_to_json"}],"edges":[]}),
    )?;
    crate::platform::save(&s, Some("test"), &w).await?;
    crate::platform::publish(&s, "test").await?;
    let job = s
        .ingest("test", "rows.csv", &b"sku\nblue\n"[..], None)
        .await?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let worker = s.clone();
    let token = cancel.clone();
    let handle = tokio::spawn(async move { worker.run(token).await });
    tokio::time::timeout(Duration::from_secs(8), async {
        while status(&s, &job).await.unwrap() != "completed" {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    cancel.cancel();
    handle.await?;
    let detail = crate::platform::inspect(&s, &job).await?;
    let row = &detail["outputs"][0];
    assert_eq!(row["parent"], detail["artifact"]);
    assert_eq!(row["node"], "convert");
    let path = PathBuf::from("artifacts").join(row["id"].as_str().unwrap());
    let tmp = tempdir()?;
    let copy = tmp.path().join("backup");
    let restored = tmp.path().join("restore");
    crate::backup::create(&s, &copy).await?;
    crate::backup::restore(&copy, &restored).await?;
    let bytes = fs::read(restored.join(&path)).await?;
    assert_eq!(blake3::hash(&bytes).to_hex().as_str(), row["checksum"]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes)?[0]["sku"],
        "blue"
    );
    let other = Store::open(restored).await?;
    assert_eq!(
        crate::platform::inspect(&other, &job).await?["outputs"],
        detail["outputs"]
    );
    sqlx::query("UPDATE jobs SET updated=0,status='running' WHERE id=?")
        .bind(&job)
        .execute(&s.db)
        .await?;
    assert_eq!(s.prune(1, true).await?, 0);
    sqlx::query("UPDATE jobs SET updated=0,status='completed' WHERE id=?")
        .bind(&job)
        .execute(&s.db)
        .await?;
    assert_eq!(s.prune(1, true).await?, 2);
    assert!(!s.root.join(path).exists());
    Ok(())
}

#[tokio::test]
async fn stale_output_and_precommit_orphan_are_never_adopted() -> Result<()> {
    let (data, s) = install().await?;
    let job = s.ingest("test", "row", &b"x"[..], None).await?;
    let claim = s.claim().await?.unwrap();
    let dir = s.root.join("artifacts");
    let scratch = s.root.join("result");
    fs::write(&scratch, b"result").await?;
    let result = || crate::engine::Checkpoint {
        vars: Default::default(),
        failure: false,
        detail: String::new(),
        node: "transform".into(),
        path: scratch.clone(),
        name: "result".into(),
        parents: vec![dir.join(&claim.artifact)],
    };
    s.action(&job, "cancel").await?;
    assert!(
        s.publish_output(&job, &claim.owner, result())
            .await
            .is_err()
    );
    // Simulate process death after filesystem publication but before SQL commit.
    let orphan = dir.join(id());
    let (temp, _, _) = s.stage(fs::File::open(&scratch).await?).await?;
    temp.persist_noclobber(&orphan)?;
    s.db.close().await;
    let s = Store::open(data.path().into()).await?;
    assert_eq!(fs::read(orphan).await?, b"result");
    assert_eq!(
        crate::platform::inspect(&s, &job).await?["outputs"],
        json!([])
    );
    assert_eq!(crate::platform::stats(&s).await?["bytes"], 1);
    Ok(())
}

#[tokio::test]
async fn corrupted_checkpoints_stop_before_delivery() -> Result<()> {
    for damage in ["content", "parents", "version", "missing"] {
        let (_dir, s) = install().await?;
        let w: Workflow = serde_json::from_value(json!({"schema":1,"name":"resume","nodes":[
            {"id":"convert","kind":"csv_to_json"},
            {"id":"send","kind":"deliver","config":{"folder":"final"}}
        ],"edges":[{"from":"convert","to":"send"}]}))?;
        crate::platform::save(&s, Some("test"), &w).await?;
        crate::platform::publish(&s, "test").await?;
        let job = s
            .ingest("test", "in.csv", &b"sku\nblue\n"[..], None)
            .await?;
        let claim = s.claim().await?.unwrap();
        let scratch = s.root.join("tmp-result");
        fs::write(&scratch, b"[]").await?;
        let path = s
            .publish_output(
                &job,
                &claim.owner,
                crate::engine::Checkpoint {
                    node: "convert".into(),
                    path: scratch,
                    name: "in.json".into(),
                    parents: vec![s.root.join("artifacts").join(claim.artifact)],
                    failure: false,
                    vars: Default::default(),
                    detail: "converted".into(),
                },
            )
            .await?;
        match damage {
            "content" => fs::write(&path, b"{}").await?,
            "parents" => {
                sqlx::query("DELETE FROM artifact_relations")
                    .execute(&s.db)
                    .await?;
            }
            "version" => {
                sqlx::query("UPDATE checkpoints SET version=1")
                    .execute(&s.db)
                    .await?;
            }
            _ => fs::remove_file(path).await?,
        }
        s.recover(true).await?;
        s.process(s.claim().await?.unwrap(), CancellationToken::new())
            .await?;
        assert_eq!(status(&s, &job).await?, "quarantined", "{damage}");
        assert!(!s.root.join("outbox/final/in.json").exists());
    }
    Ok(())
}

#[tokio::test]
async fn interrupted_external_dispatch_requires_operator_review() -> Result<()> {
    for kind in ["exec.local", "upload.archive"] {
        let (_dir, s) = install().await?;
        let job = s.ingest("test", "in", &b"data"[..], None).await?;
        let claim = s.claim().await?.unwrap();
        sqlx::query(
            "INSERT INTO job_steps(job,attempt,node,status,detail) VALUES(?,?,'send','running',?)",
        )
        .bind(&job)
        .bind(claim.attempt)
        .bind(kind)
        .execute(&s.db)
        .await?;
        s.recover(true).await?;
        assert_eq!(status(&s, &job).await?, "recovery_required");
        assert!(s.claim().await?.is_none());
        s.action(&job, "retry").await?;
        let retry = s.claim().await?.unwrap();
        assert_eq!(retry.first_attempt, 2);
        s.recover(true).await?;
        assert_eq!(status(&s, &job).await?, "queued");
    }
    Ok(())
}

#[tokio::test]
async fn restart_preserves_failure_route_and_committed_delivery() -> Result<()> {
    let (_dir, s) = install().await?;
    let w: Workflow = serde_yaml_ng::from_str(include_str!("../../examples/route.yaml"))?;
    crate::platform::save(&s, Some("test"), &w).await?;
    crate::platform::publish(&s, "test").await?;
    let job = s.ingest("test", "in.txt", &b"one"[..], None).await?;
    s.process(s.claim().await?.unwrap(), CancellationToken::new())
        .await?;
    let target = s.root.join("outbox/review/in.txt");
    assert_eq!(fs::read(&target).await?, b"one");
    // Simulate interruption after the last node commit and external consumption.
    fs::remove_file(&target).await?;
    sqlx::query("UPDATE jobs SET status='running',lease=0 WHERE id=?")
        .bind(&job)
        .execute(&s.db)
        .await?;
    s.recover(false).await?;
    s.process(s.claim().await?.unwrap(), CancellationToken::new())
        .await?;
    assert_eq!(status(&s, &job).await?, "completed");
    assert!(!target.exists());
    assert!(!s.root.join("outbox/documents/in.txt").exists());
    let steps = crate::platform::inspect(&s, &job).await?;
    for (node, state) in [
        ("check", "failed"),
        ("review", "completed"),
        ("documents", "skipped"),
    ] {
        assert!(
            steps["steps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["attempt"] == 2 && e["node"] == node && e["status"] == state)
        );
    }
    Ok(())
}

#[tokio::test]
async fn automatic_retry_keeps_epoch_but_operator_retry_starts_fresh() -> Result<()> {
    let (_dir, s) = install().await?;
    let w: Workflow = serde_json::from_value(json!({"schema":1,"name":"retry","nodes":[
        {"id":"convert","kind":"csv_to_json"},
        {"id":"slow","kind":"delay","timeout":1,"config":{"seconds":2}}
    ],"edges":[{"from":"convert","to":"slow"}],"attempts":2}))?;
    crate::platform::save(&s, Some("test"), &w).await?;
    crate::platform::publish(&s, "test").await?;
    let job = s.ingest("test", "in.csv", &b"id\n1\n"[..], None).await?;
    for (attempt, expected, outputs) in [
        (1, "retry_scheduled", 1),
        (2, "failed", 1),
        (3, "retry_scheduled", 2),
    ] {
        if attempt == 3 {
            s.action(&job, "retry").await?;
        }
        sqlx::query("UPDATE jobs SET due=0 WHERE id=?")
            .bind(&job)
            .execute(&s.db)
            .await?;
        let claim = s.claim().await?.unwrap();
        assert_eq!(claim.attempt, attempt);
        s.process(claim, CancellationToken::new()).await?;
        let detail = crate::platform::inspect(&s, &job).await?;
        assert_eq!(detail["status"], expected);
        assert_eq!(detail["outputs"].as_array().unwrap().len(), outputs);
    }
    Ok(())
}
