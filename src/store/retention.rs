//! Offline expiry. Commit intent before unlink so restart can finish the operation.
use super::*;

impl Store {
    pub async fn prune(&self, days: u32, apply: bool) -> Result<i64> {
        ensure!(days > 0, "Use a positive retention period");
        macro_rules! eligible {()=>{"SELECT id FROM retained a WHERE EXISTS(SELECT 1 FROM artifact_usage WHERE artifact=a.id)
 AND NOT EXISTS(SELECT 1 FROM artifact_usage u JOIN jobs j ON u.job=j.id WHERE u.artifact=a.id AND (status!='completed' OR updated>=unixepoch()-?*86400))"}}
        if !apply {
            return Ok(
                sqlx::query_scalar(concat!("SELECT count(*) FROM (", eligible!(), ")"))
                    .bind(days)
                    .fetch_one(&self.db)
                    .await?,
            );
        }
        let count = sqlx::query(concat!("INSERT INTO expired(artifact) ", eligible!()))
            .bind(days)
            .execute(&self.db)
            .await?
            .rows_affected();
        self.finish_removals().await?;
        Ok(count as i64)
    }
    pub(super) async fn finish_removals(&self) -> Result<()> {
        let dir = self.root.join("artifacts");
        loop {
            let ids = sqlx::query_scalar::<_, String>(
                "SELECT artifact FROM expired WHERE removed IS NULL LIMIT 256",
            )
            .fetch_all(&self.db)
            .await?;
            if ids.is_empty() {
                return Ok(());
            }
            for id in &ids {
                ensure!(Uuid::parse_str(id)?.to_string() == *id, "Invalid artifact");
                if let Err(e) = fs::remove_file(dir.join(id)).await
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(e.into());
                }
            }
            fs::File::open(&dir).await?.sync_all().await?;
            sqlx::query("UPDATE expired SET removed=unixepoch() WHERE artifact IN (SELECT value FROM json_each(?))").bind(serde_json::to_string(&ids)?).execute(&self.db).await?;
        }
    }
}
#[tokio::test]
async fn expiry_protects_active_jobs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let s = Store::open(dir.path().into()).await?;
    sqlx::raw_sql("INSERT INTO workflows VALUES('w','name','{}',1,0); INSERT INTO versions VALUES('w',1,'{}')").execute(&s.db).await?;
    let k = s.ingest("w", "test", &b"test"[..], None).await?;
    assert_eq!(s.prune(1, true).await?, 0);
    sqlx::query("UPDATE jobs SET status='completed',updated=0 WHERE id=?")
        .bind(k)
        .execute(&s.db)
        .await?;
    assert_eq!(s.prune(1, false).await?, 1);
    assert_eq!(s.prune(1, true).await?, 1);
    assert_eq!(s.prune(1, true).await?, 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT bytes FROM storage_totals")
            .fetch_one(&s.db)
            .await?,
        0
    );
    assert!(
        fs::read_dir(s.root.join("artifacts"))
            .await?
            .next_entry()
            .await?
            .is_none()
    );
    Ok(())
}
