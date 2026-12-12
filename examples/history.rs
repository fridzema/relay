//! Run with cargo run --example history. Creates only disposable data.
use relay::{engine::Workflow, platform, store::Store};
use serde_json::json;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let s = Store::open(root.path().into()).await?;
    let w: Workflow = serde_json::from_value(
        json!({"schema":1,"name":"History","nodes":[{"id":"check","kind":"exists"}],"edges":[]}),
    )?;
    let result = platform::save(&s, None, &w).await?;
    let id = result["id"].as_str().unwrap();
    platform::publish(&s, id).await?;
    let seed = s.ingest(id, "data", tokio::io::empty(), None).await?;
    sqlx::query("UPDATE jobs SET status='completed' WHERE id=?")
        .bind(&seed)
        .execute(&s.db)
        .await?;
    let start = Instant::now();
    sqlx::query("WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<99999)
 INSERT INTO jobs(id,workflow,version,artifact,status,attempt)
 SELECT lower(hex(randomblob(16))),workflow,version,artifact,'completed',1 FROM seq JOIN jobs WHERE id=?")
 .bind(seed).execute(&s.db).await?;
    println!("Seeded in {:?}", start.elapsed());
    let start = Instant::now();
    assert_eq!(platform::stats(&s).await?["jobs"], 100000);
    println!("Stats {:?}", start.elapsed());
    let start = Instant::now();
    for _ in 0..50 {
        let page=platform::rows(&s,"SELECT id,workflow,version,status,attempt,error FROM jobs ORDER BY rowid DESC LIMIT 100",None).await?;
        assert_eq!(page.as_array().unwrap().len(), 100);
    }
    println!("Latest 100 mean {:?}", start.elapsed() / 50);
    let start = Instant::now();
    let job = s.ingest(id, "sample", &b"test"[..], None).await?;
    let token = CancellationToken::new();
    let stop = token.clone();
    let worker = s.clone();
    let task = tokio::spawn(async move {
        worker.run(stop).await;
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
                .bind(&job)
                .fetch_one(&s.db)
                .await?;
            if status == "completed" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    println!("Ingest through completion {:?}", start.elapsed());
    token.cancel();
    task.await?;
    s.db.close().await;
    println!(
        "Database {} bytes",
        root.path().join("relay.db").metadata()?.len()
    );
    Ok(())
}
