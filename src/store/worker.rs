use super::*;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

#[derive(sqlx::FromRow, Debug)]
struct Claim {
    id: String,
    owner: String,
    attempt: i64,
    first_attempt: i64,
    workflow: String,
    version: i64,
    artifact: String,
}
impl Store {
    pub async fn run(&self, shutdown: CancellationToken) {
        let mut pool = JoinSet::new();
        let mut ticks = tokio::time::interval(Duration::from_millis(250));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let sources = self.clone();
        let token = shutdown.clone();
        let scanner = tokio::spawn(async move {
            tokio::select! {
                _ = token.cancelled() => {},
                _ = sources.scan() => {},
                _ = sources.remote_scan() => {}
            }
        });
        // The server holds the exclusive data directory lock, so no workers
        // from a previous server can still be active at startup.
        if let Err(e) = self.recover(true).await {
            tracing::error!(%e,"startup recovery failed");
        }
        let mut check = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => break,
                Some(result) = pool.join_next() => report(result),
                _ = check.tick() => {
                    if let Err(e) = self.recover(false).await {
                        tracing::error!(%e,"lease recovery failed");
                    }
                },
                _ = ticks.tick() => {
                    while pool.len() < self.workers && !shutdown.is_cancelled() {
                        let Ok(active)=self.maintenance.clone().try_read_owned() else { break };
                        match self.claim().await {
                            Ok(Some(claim)) => {
                                let worker = self.clone();
                                let stop = shutdown.clone();
                                pool.spawn(async move { let _active=active; worker.process(claim, stop).await });
                            }
                            Ok(None) => break,
                            Err(e) => {
                                tracing::error!(%e,"claim failed");
                                break;
                            }
                        }
                    }
                }
            }
        }
        while let Some(result) = pool.join_next().await {
            report(result);
        }
        if let Err(e) = scanner.await {
            tracing::error!(%e,"source task failed");
        }
    }
    async fn recover(&self, startup: bool) -> Result<()> {
        // A crash consumes an attempt. Never silently loop on a crashing input.
        sqlx::query("UPDATE jobs AS j SET status=CASE WHEN
 EXISTS(SELECT 1 FROM uncertain_dispatch u WHERE u.job=j.id AND u.attempt=j.attempt)
 OR attempt-first_attempt+1>=
 coalesce((SELECT json_extract(definition,'$.attempts') FROM versions WHERE workflow=j.workflow AND version=j.version),1)
 THEN 'recovery_required' ELSE 'queued' END, owner=NULL, lease=0,
 updated=unixepoch(),error=CASE WHEN EXISTS(
 SELECT 1 FROM uncertain_dispatch u WHERE u.job=j.id AND u.attempt=j.attempt)
 THEN 'Interrupted external action. Check the destination or tool before retrying.'
 ELSE 'Worker interrupted' END WHERE status='running' AND (lease<=unixepoch() OR ?)")
 .bind(startup).execute(&self.db).await?;
        Ok(())
    }
    async fn claim(&self) -> Result<Option<Claim>> {
        let claim = sqlx::query_as::<_, Claim>(
            "UPDATE jobs SET owner=?, lease=unixepoch()+30,updated=unixepoch(),
 status='running',attempt=attempt+1,error=NULL WHERE id=(
 SELECT j.id FROM jobs j JOIN workflows w ON w.id=j.workflow
 JOIN versions v ON v.workflow=j.workflow AND v.version=j.version
 WHERE w.paused=0 AND j.status IN ('queued','retry_scheduled') AND j.due<=unixepoch()
 AND (SELECT count(*) FROM jobs r WHERE r.status='running' AND r.workflow=j.workflow)
 <coalesce(json_extract(v.definition,'$.concurrency'),1)
 ORDER BY j.due,j.rowid LIMIT 1)
 RETURNING id,owner,attempt,first_attempt,workflow,version,artifact",
        )
        .bind(id())
        .fetch_optional(&self.db)
        .await?;
        Ok(claim)
    }
    pub async fn action(&self, job: &str, action: &str) -> Result<()> {
        let sql = match action {
            "cancel" => {
                "UPDATE jobs SET status='cancelled',updated=unixepoch(),owner=NULL,lease=0 WHERE id=? AND status IN ('queued','running','retry_scheduled','recovery_required')"
            }
            "retry" => {
                "UPDATE jobs SET status='queued',updated=unixepoch(),due=unixepoch(),first_attempt=attempt+1,error=NULL WHERE id=? AND status IN ('failed','quarantined','cancelled','recovery_required')"
            }
            _ => anyhow::bail!("unknown job action"),
        };
        ensure!(
            sqlx::query(sql)
                .bind(job)
                .execute(&self.db)
                .await?
                .rows_affected()
                == 1,
            "invalid job transition"
        );
        if action == "cancel" {
            self.cancellations.notify_waiters();
        }
        Ok(())
    }
    async fn process(&self, claim: Claim, shutdown: CancellationToken) -> Result<()> {
        let Claim {
            id: job,
            owner,
            attempt,
            first_attempt,
            workflow,
            version,
            artifact,
        } = claim;
        tracing::info!(%job,attempt,"running");
        let def: String =
            sqlx::query_scalar("SELECT definition FROM versions WHERE workflow=? AND version=?")
                .bind(&workflow)
                .bind(version)
                .fetch_one(&self.db)
                .await?;
        let w: Workflow = serde_json::from_str(&def)?;
        let (name, expected): (String, String) =
            sqlx::query_as("SELECT name,checksum FROM artifacts WHERE id=?")
                .bind(&artifact)
                .fetch_one(&self.db)
                .await?;
        let input = self.root.join("artifacts").join(&artifact);
        let checkpoint = |node: String, status: String, detail: String| {
            let db = &self.db;
            let job = &job;
            let owner = &owner;
            async move {
                let written = sqlx::query(
                    "INSERT INTO job_steps(job,attempt,node,status,detail)
 SELECT id,attempt,?,?,? FROM jobs WHERE id=? AND owner=? AND lease>unixepoch()",
                )
                .bind(&node)
                .bind(&status)
                .bind(detail)
                .bind(job)
                .bind(owner)
                .execute(db)
                .await?;
                ensure!(written.rows_affected() == 1, "lease lost");
                tracing::info!(%job,%node,%status,attempt,"checkpoint");
                Ok(())
            }
        };
        let execution = async {
            checkpoints::verify(&input, &expected).await?;
            let saved = if attempt > first_attempt {
                self.resume(&job, first_attempt, &workflow, version, &artifact)
                    .await?
            } else {
                Default::default()
            };
            let journal = crate::engine::Journal {
                saved,
                record: |out| self.publish_output(&job, &owner, out),
            };
            crate::engine::run_graph(&w, &input, &name, &self.root, &job, checkpoint, journal).await
        };
        tokio::pin!(execution);
        let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let result =
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => return Ok(()),
                    _ = self.cancellations.notified() => {},
                    _ = heartbeat.tick() => {},
                    outcome = &mut execution => break outcome,
                }
                let renewal = sqlx::query(
                "UPDATE jobs SET lease=unixepoch()+30 WHERE id=? AND owner=? AND lease>unixepoch()",
            ).bind(&job).bind(&owner).execute(&self.db).await?;
                if renewal.rows_affected() != 1 {
                    return Ok(());
                }
            };
        let (status, error, delay) = match result {
            Ok(()) => ("completed", None, 0),
            Err(e) => {
                let transient = e.downcast_ref::<std::io::Error>().is_some();
                let round = attempt - first_attempt + 1;
                let message = Some(e.to_string().chars().take(512).collect::<String>());
                if sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM uncertain_dispatch WHERE job=? AND attempt=?)",
                )
                .bind(&job)
                .bind(attempt)
                .fetch_one(&self.db)
                .await?
                {
                    (
                        "recovery_required",
                        Some(format!(
                            "Check external action before retrying. {}",
                            message.as_deref().unwrap_or_default()
                        )),
                        0,
                    )
                } else if transient && round < i64::from(w.attempts) {
                    let jitter =
                        blake3::hash(format!("{job}:{attempt}").as_bytes()).as_bytes()[0] % 3;
                    (
                        "retry_scheduled",
                        message,
                        (1i64 << round.min(9)) + i64::from(jitter),
                    )
                } else if transient {
                    ("failed", message, 0)
                } else {
                    ("quarantined", message, 0)
                }
            }
        };
        let changed=sqlx::query("UPDATE jobs SET status=?,error=?,owner=NULL,lease=0,due=unixepoch()+?,updated=unixepoch()
 WHERE id=? AND owner=? AND lease>unixepoch()")
 .bind(status).bind(error).bind(delay).bind(&job).bind(&owner).execute(&self.db).await?;
        ensure!(
            changed.rows_affected() == 1,
            "job cancelled or ownership lost"
        );
        tracing::info!(%job,attempt,status,"finished");
        Ok(())
    }
}

fn report(result: Result<Result<()>, tokio::task::JoinError>) {
    if let Err(e) = result.map_err(anyhow::Error::from).and_then(|r| r) {
        tracing::error!(%e,"worker interrupted");
    }
}
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
