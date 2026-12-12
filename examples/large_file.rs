//! Exercise durable ingestion, worker re-hashing and verified local delivery.
//! Needs 6 GiB free under TMPDIR. No input files or network required.
use anyhow::{Result, ensure};
use relay::{platform, store::Store};
use serde_json::json;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<()> {
    const SIZE: u64 = 2 * 1024 * 1024 * 1024;
    let root = tempfile::tempdir()?;
    ensure!(
        fs2::available_space(root.path())? >= 3 * SIZE,
        "Requires 6 GiB temporary space"
    );
    let store = Store::open(root.path().into()).await?;
    let workflow = serde_json::from_value(json!({
        "name":"2 GiB streaming check","schema":1,"edges":[],
        "nodes":[{"id":"publish","kind":"deliver","config":{"folder":"output"}}]
    }))?;
    let result = platform::save(&store, None, &workflow).await?;
    let id = result["id"].as_str().unwrap();
    platform::publish(&store, id).await?;
    let start = Instant::now();
    let job = store
        .ingest(id, "file.bin", tokio::io::repeat(0x71).take(SIZE), None)
        .await?;
    let ingest = start.elapsed();
    let token = CancellationToken::new();
    let worker = store.clone();
    let stop = token.clone();
    let task = tokio::spawn(async move { worker.run(stop).await });
    let checksum=tokio::time::timeout(Duration::from_secs(360),async{
        loop{
            let (status,hash):(String,String)=sqlx::query_as("SELECT status,checksum FROM jobs JOIN artifacts ON artifact=artifacts.id WHERE jobs.id=?").bind(&job).fetch_one(&store.db).await?;
            match status.as_str(){
              "completed"=>return Ok::<_,anyhow::Error>(hash),
              "running"|"queued"=>tokio::time::sleep(Duration::from_millis(25)).await,
              _=>anyhow::bail!("Unexpected state {status}")
            }
        }
    }).await??;
    token.cancel();
    task.await?;
    let elapsed = start.elapsed();
    let file = std::fs::File::open(root.path().join("outbox/output/file.bin"))?;
    ensure!(file.metadata()?.len() == SIZE, "Wrong file size");
    ensure!(
        blake3::Hasher::new()
            .update_reader(file)?
            .finalize()
            .to_hex()
            .as_str()
            == checksum,
        "Incorrect delivery"
    );
    println!(
        "Ingest {ingest:?}, total {elapsed:?}, {:.1} MiB/s end to end",
        2048.0 / elapsed.as_secs_f64()
    );
    store.db.close().await;
    Ok(())
}
