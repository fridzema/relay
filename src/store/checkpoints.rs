//! Durable node boundaries. No scratch paths or absolute paths are persisted.
use super::*;
use crate::engine::Checkpoint;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(sqlx::FromRow)]
struct Saved {
    node: String,
    artifact: String,
    name: String,
    parents: String,
    variables: String,
    failure: bool,
    attempt: i64,
    checksum: String,
    version: i64,
    workflow: String,
}

fn managed(dir: &Path, key: &str) -> Result<PathBuf> {
    ensure!(
        Uuid::parse_str(key)?.to_string() == key,
        "Invalid checkpoint artifact"
    );
    Ok(dir.join(key))
}

pub(super) async fn verify(path: &Path, expected: &str) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path).await?.is_file(),
        "Unsafe managed file"
    );
    let mut file = fs::File::open(path).await?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    ensure!(
        h.finalize().to_hex().as_str() == expected,
        "managed artifact checksum mismatch"
    );
    Ok(())
}

impl Store {
    pub(super) async fn resume(
        &self,
        job: &str,
        epoch: i64,
        workflow: &str,
        version: i64,
        original: &str,
    ) -> Result<BTreeMap<String, Checkpoint>> {
        let rows=sqlx::query_as::<_,Saved>("SELECT c.*,a.checksum FROM checkpoints c LEFT JOIN retained a ON a.id=c.artifact WHERE c.job=? AND c.epoch=?")
            .bind(job).bind(epoch).fetch_all(&self.db).await?;
        let dir = self.root.join("artifacts");
        let mut verified = BTreeSet::from([original.to_owned()]);
        let mut saved = BTreeMap::new();
        for row in rows {
            ensure!(
                row.version == version && row.workflow == workflow,
                "workflow checkpoint mismatch"
            );
            let path = managed(&dir, &row.artifact)?;
            let parents: Vec<String> = serde_json::from_str(&row.parents)?;
            if !parents.contains(&row.artifact) {
                let actual=sqlx::query_scalar::<_,String>("SELECT parent FROM artifact_relations JOIN outputs ON child=artifact WHERE artifact=? AND job=? AND attempt=? AND node=?")
                  .bind(&row.artifact).bind(job).bind(row.attempt).bind(&row.node).fetch_all(&self.db).await?;
                ensure!(
                    !actual.is_empty()
                        && actual.iter().collect::<BTreeSet<_>>() == parents.iter().collect(),
                    "invalid checkpoint lineage"
                );
            }
            if verified.insert(row.artifact) {
                verify(&path, &row.checksum).await.map_err(|_| {
                    anyhow::anyhow!("Checkpoint verification failed for {}", row.node)
                })?;
            }
            saved.insert(
                row.node.clone(),
                Checkpoint {
                    node: row.node,
                    path,
                    name: row.name,
                    vars: serde_json::from_str(&row.variables)?,
                    parents: parents
                        .iter()
                        .map(|k| managed(&dir, k))
                        .collect::<Result<_>>()?,
                    failure: row.failure,
                    detail: String::new(),
                },
            );
        }
        Ok(saved)
    }

    pub(super) async fn publish_output(
        &self,
        job: &str,
        owner: &str,
        out: Checkpoint,
    ) -> Result<PathBuf> {
        let dir = self.root.join("artifacts");
        let key = |path: &PathBuf| -> Result<String> {
            let id = path
                .file_name()
                .and_then(|s| s.to_str())
                .context("Invalid parent")?;
            ensure!(&managed(&dir, id)? == path, "Unknown parent");
            Ok(id.to_owned())
        };
        let parents = out.parents.iter().map(key).collect::<Result<Vec<_>>>()?;
        let (artifact, staged) = if out.parents.contains(&out.path) {
            (key(&out.path)?, None)
        } else {
            ensure!(
                fs::symlink_metadata(&out.path).await?.is_file(),
                "Invalid output"
            );
            (
                id(),
                Some(self.stage(fs::File::open(&out.path).await?).await?),
            )
        };
        let path = dir.join(&artifact);
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        if let Some((temp, size, hash)) = staged {
            let used: i64 = sqlx::query_scalar("SELECT bytes FROM storage_totals WHERE id=1")
                .fetch_one(&mut *tx)
                .await?;
            ensure!(size <= self.quota - used, "storage quota reached");
            let mime = mime_guess::from_path(&out.name)
                .first_or_octet_stream()
                .to_string();
            sqlx::query("INSERT INTO artifacts(id,name,size,mime,checksum,source) VALUES(?,?,?,?,?,'derived')")
               .bind(&artifact).bind(&out.name).bind(size).bind(mime).bind(hash).execute(&mut *tx).await?;
            let row=sqlx::query("INSERT INTO outputs(artifact,job,attempt,node) SELECT ?,id,attempt,? FROM jobs WHERE id=? AND owner=? AND lease>unixepoch() AND status='running'")
               .bind(&artifact).bind(&out.node).bind(job).bind(owner).execute(&mut *tx).await?;
            ensure!(row.rows_affected() == 1, "lease lost");
            for parent in &parents {
                sqlx::query("INSERT INTO artifact_relations(child,parent) VALUES(?,?) ON CONFLICT DO NOTHING")
                    .bind(&artifact).bind(parent).execute(&mut *tx).await?;
            }
            temp.persist_noclobber(&path)?;
            #[cfg(unix)]
            fs::File::open(dir).await?.sync_all().await?;
        }
        let written=sqlx::query("INSERT INTO checkpoints(job,epoch,node,attempt,workflow,version,artifact,name,variables,parents,failure)
            SELECT id,first_attempt,?,attempt,workflow,version,?,?,?,?,? FROM jobs WHERE id=? AND owner=? AND status='running' AND lease>unixepoch()")
            .bind(&out.node).bind(&artifact).bind(out.name).bind(serde_json::to_string(&out.vars)?)
            .bind(serde_json::to_string(&parents)?).bind(out.failure).bind(job).bind(owner).execute(&mut *tx).await?;
        ensure!(written.rows_affected() == 1, "lease lost");
        let status = if out.failure { "failed" } else { "completed" };
        sqlx::query("INSERT INTO job_steps(job,attempt,node,status,detail) SELECT id,attempt,?,?,? FROM jobs WHERE id=?")
            .bind(&out.node).bind(status).bind(out.detail).bind(job).execute(&mut *tx).await?;
        tx.commit().await?;
        tracing::info!(%job,node=%out.node,status,"checkpoint committed");
        Ok(path)
    }
}
