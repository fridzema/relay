//! Workflow language v1. The executor has no dependencies on SQLite or HTTP.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

mod commands;
mod native;
mod processors;
mod registry;
pub mod remotes;
pub use registry::manifests;

fn concurrency() -> u32 {
    2
}
fn attempts() -> u32 {
    3
}
fn timeout() -> u64 {
    300
}
fn config() -> Value {
    json!({})
}
fn success() -> String {
    "success".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    #[serde(default)]
    pub watch: Watch,
    pub schema: u32,
    pub name: String,
    pub source: Option<String>,
    #[serde(default = "concurrency")]
    pub concurrency: u32,
    #[serde(default = "attempts")]
    pub attempts: u32,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub kind: String,
    #[serde(default = "config")]
    pub config: Value,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default = "timeout")]
    pub timeout: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(default = "success")]
    pub on: String,
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn safe_name(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 240
            && !s.starts_with('.')
            && !s.contains(['/', '\\', ':'])
            && !s.chars().any(char::is_control),
        "unsafe filename"
    );
    Ok(())
}

impl Workflow {
    pub fn validate(&self) -> Result<()> {
        for pattern in self.watch.include.iter().chain(self.watch.exclude.iter()) {
            globset::Glob::new(pattern)?;
        }
        ensure!(self.schema == 1, "unsupported workflow schema, expected 1");
        ensure!(
            !self.name.trim().is_empty() && self.name.len() <= 128,
            "name must contain 1–128 bytes"
        );
        ensure!(
            self.source.as_deref().is_none_or(identifier),
            "invalid source folder"
        );
        ensure!(
            (1..=64).contains(&self.concurrency) && (1..=64).contains(&self.attempts),
            "concurrency and attempts must be 1–64"
        );
        ensure!(
            (1..=128).contains(&self.nodes.len()) && self.edges.len() <= 512,
            "expected 1–128 nodes and at most 512 edges"
        );
        ensure!(
            self.variables.len() <= 64
                && self
                    .variables
                    .iter()
                    .all(|(k, v)| identifier(k) && v.len() <= 240),
            "invalid variables"
        );
        let mut ids = BTreeSet::new();
        for n in &self.nodes {
            ensure!(
                identifier(&n.id) && ids.insert(n.id.as_str()),
                "invalid or duplicate node id"
            );
            ensure!(
                (1..=86400).contains(&n.timeout),
                "{}: timeout must be 1–86400 seconds",
                n.id
            );
            registry::validate(n)
                .with_context(|| format!("{}: invalid {} configuration", n.id, n.kind))?;
        }
        let mut seen = BTreeSet::new();
        for e in &self.edges {
            ensure!(
                ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()),
                "edge references unknown node"
            );
            ensure!(
                matches!(e.on.as_str(), "success" | "failure")
                    && seen.insert((&e.from, &e.to, &e.on)),
                "invalid or duplicate route"
            );
        }
        let mut visited = BTreeSet::new();
        while !ids.is_empty() {
            let ready: Vec<_> = ids
                .iter()
                .copied()
                .filter(|id| self.incoming(id).all(|e| visited.contains(e.from.as_str())))
                .collect();
            ensure!(!ready.is_empty(), "workflow contains a cycle");
            ensure!(
                !visited.is_empty() || ready.len() == 1,
                "workflow must have exactly one entry node, other nodes are unreachable"
            );
            for id in ready {
                ids.remove(id);
                visited.insert(id);
            }
        }
        Ok(())
    }
    fn incoming(&self, id: &str) -> impl Iterator<Item = &Edge> {
        self.edges.iter().filter(move |e| e.to == id)
    }
}
#[derive(Clone)]
struct Artifact {
    path: PathBuf,
    name: String,
    vars: BTreeMap<String, String>,
}
enum State {
    Skipped,
    Output(&'static str, Artifact),
}
struct Abort(Arc<AtomicBool>);
impl Drop for Abort {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn step(
    n: &Node,
    inputs: Vec<Artifact>,
    dir: Arc<tempfile::TempDir>,
    root: &Path,
    job: &str,
) -> Result<(Artifact, String)> {
    if n.kind == "https" {
        let msg = crate::endpoints::post(
            root,
            n.config["endpoint"].as_str().context("Missing endpoint")?,
            &inputs[0].path,
            job,
            &n.id,
        )
        .await?;
        return Ok((inputs[0].clone(), msg));
    }
    if n.kind == "delay" {
        tokio::time::sleep(Duration::from_secs(
            n.config["seconds"].as_u64().unwrap_or_default(),
        ))
        .await;
        return Ok((inputs[0].clone(), "delay elapsed".into()));
    }
    // Cap concurrent CPU and memory intensive conversions across all jobs.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let slot = SLOTS.acquire().await?;
    if let Some((direction, alias)) = n.kind.split_once('.')
        && matches!(direction, "upload" | "download")
    {
        return remotes::transfer(direction, alias, &n.id, job, inputs[0].clone(), dir.path())
            .await;
    }
    if let Some(tool) = commands::find(&n.kind) {
        return commands::run(tool, inputs, dir.path()).await;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let _guard = Abort(cancel.clone());
    let n = n.clone();
    let root = root.to_owned();
    let job = job.to_owned();
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        processors::process(&n, inputs, dir.path(), &root, &job, &cancel)
    })
    .await?
}

pub(crate) struct Checkpoint {
    pub vars: BTreeMap<String, String>,
    pub failure: bool,
    pub detail: String,
    pub node: String,
    pub name: String,
    pub path: PathBuf,
    pub parents: Vec<PathBuf>,
}

/// Resolve each layer in parallel. Inputs and checkpoint order follow node IDs,
/// independent of worker completion order. Unhandled failures drain sibling paths.
pub async fn execute<F, Fut>(
    w: &Workflow,
    input: &Path,
    name: &str,
    root: &Path,
    job: &str,
    checkpoint: F,
) -> Result<()>
where
    F: Fn(String, String, String) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let record = |out: Checkpoint| {
        let callback = &checkpoint;
        async move {
            callback(
                out.node,
                if out.failure { "failed" } else { "completed" }.into(),
                out.detail,
            )
            .await?;
            Ok(out.path)
        }
    };
    run_graph(
        w,
        input,
        name,
        root,
        job,
        &checkpoint,
        Journal {
            saved: BTreeMap::new(),
            record,
        },
    )
    .await
}

pub(crate) struct Journal<P> {
    pub saved: BTreeMap<String, Checkpoint>,
    pub record: P,
}

// Validate all saved ancestry before permitting any new side effects. An inactive
// route can be reconstructed only when every predecessor has been resolved.
fn restore(
    w: &Workflow,
    original: &Artifact,
    mut saved: BTreeMap<String, Checkpoint>,
) -> Result<BTreeMap<String, State>> {
    let mut states = BTreeMap::new();
    while !saved.is_empty() {
        let before = states.len();
        for n in &w.nodes {
            if states.contains_key(&n.id)
                || !w.incoming(&n.id).all(|e| states.contains_key(&e.from))
            {
                continue;
            }
            let parents = active_inputs(w, &n.id, &states, original);
            if parents.is_empty() {
                ensure!(!saved.contains_key(&n.id), "checkpoint on inactive route");
                states.insert(n.id.clone(), State::Skipped);
            } else if let Some(c) = saved.remove(&n.id) {
                ensure!(
                    parents.iter().map(|p| &p.path).eq(c.parents.iter()),
                    "checkpoint ancestry mismatch"
                );
                safe_name(&c.name)?;
                if c.failure {
                    ensure!(
                        w.edges.iter().any(|e| e.from == n.id && e.on == "failure")
                            && c.path == parents[0].path,
                        "invalid failure checkpoint"
                    );
                }
                let port = if c.failure { "failure" } else { "success" };
                states.insert(
                    n.id.clone(),
                    State::Output(
                        port,
                        Artifact {
                            path: c.path,
                            name: c.name,
                            vars: c.vars,
                        },
                    ),
                );
            }
        }
        ensure!(states.len() > before, "incomplete checkpoint chain");
    }
    Ok(states)
}

fn active_inputs(
    w: &Workflow,
    id: &str,
    states: &BTreeMap<String, State>,
    original: &Artifact,
) -> Vec<Artifact> {
    let mut inputs = BTreeMap::new();
    for e in w.incoming(id) {
        if let State::Output(port, a) = &states[&e.from]
            && *port == e.on
        {
            inputs.insert(e.from.clone(), a.clone());
        }
    }
    if w.incoming(id).next().is_none() {
        inputs.insert(String::new(), original.clone());
    }
    inputs.into_values().collect()
}

pub(crate) async fn run_graph<F, Fut, P, Published>(
    w: &Workflow,
    input: &Path,
    name: &str,
    root: &Path,
    job: &str,
    checkpoint: F,
    journal: Journal<P>,
) -> Result<()>
where
    F: Fn(String, String, String) -> Fut,
    Fut: Future<Output = Result<()>>,
    P: Fn(Checkpoint) -> Published,
    Published: Future<Output = Result<PathBuf>>,
{
    use futures_util::{StreamExt, stream};
    w.validate()?;
    safe_name(name)?;
    let original = Artifact {
        path: input.to_owned(),
        name: name.into(),
        vars: w.variables.clone(),
    };
    let tmp = root.join("tmp");
    tokio::fs::create_dir_all(&tmp).await?;
    let dir = Arc::new(tempfile::tempdir_in(tmp)?);
    let mut states = restore(w, &original, journal.saved)?;
    for (node, state) in &states {
        let status = match state {
            State::Skipped => "skipped",
            State::Output("success", _) => "completed",
            State::Output(_, _) => "failed",
        };
        checkpoint(
            node.clone(),
            status.into(),
            "Restored from verified checkpoint".into(),
        )
        .await?;
    }
    let mut blocked = BTreeSet::new();
    let mut failure: Option<anyhow::Error> = None;
    while states.len() < w.nodes.len() {
        let mut ready = Vec::new();
        for n in &w.nodes {
            if states.contains_key(&n.id)
                || !w.incoming(&n.id).all(|e| states.contains_key(&e.from))
            {
                continue;
            }
            // A join downstream of an unhandled error must not consume
            // partial input. Independent branches can still finish.
            let inputs = if w.incoming(&n.id).any(|e| blocked.contains(&e.from)) {
                blocked.insert(n.id.clone());
                Vec::new()
            } else {
                active_inputs(w, &n.id, &states, &original)
            };
            ready.push((n.clone(), inputs));
        }
        ready.sort_by_key(|(n, _)| n.id.clone());
        let mut tasks = stream::iter(ready)
            .map(|(n, inputs)| {
                let dir = dir.clone();
                let cb = &checkpoint;
                async move {
                    let Some(first) = inputs.first().cloned() else {
                        return Ok::<_, anyhow::Error>((n, None));
                    };
                    cb(n.id.clone(), "running".into(), n.kind.clone()).await?;
                    let parents = inputs.iter().map(|a| a.path.clone()).collect::<Vec<_>>();
                    let result = tokio::time::timeout(
                        Duration::from_secs(n.timeout),
                        step(&n, inputs, dir, root, job),
                    )
                    .await
                    .unwrap_or_else(|_| {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "step deadline exceeded",
                        )
                        .into())
                    });
                    Ok((n, Some((first, result, parents))))
                }
            })
            .buffered(w.concurrency as usize);
        while let Some(task) = tasks.next().await {
            let (n, result) = task?;
            let Some((first, result, parents)) = result else {
                checkpoint(n.id.clone(), "skipped".into(), "inactive route".into()).await?;
                states.insert(n.id, State::Skipped);
                continue;
            };
            let (mut output, detail, failed) = match result {
                Ok((out, msg)) => (out, msg, false),
                Err(err) => {
                    let msg = err.to_string();
                    if !w.edges.iter().any(|e| e.from == n.id && e.on == "failure") {
                        if failure.as_ref().is_none_or(|e| e.is::<std::io::Error>()) {
                            failure = Some(err);
                        }
                        checkpoint(n.id.clone(), "failed".into(), msg).await?;
                        blocked.insert(n.id.clone());
                        states.insert(n.id, State::Skipped);
                        continue;
                    }
                    (first, msg, true)
                }
            };
            safe_name(&output.name)?;
            output.path = (journal.record)(Checkpoint {
                node: n.id.clone(),
                path: output.path,
                name: output.name.clone(),
                vars: output.vars.clone(),
                parents,
                failure: failed,
                detail,
            })
            .await?;
            let state = State::Output(if failed { "failure" } else { "success" }, output);
            states.insert(n.id.clone(), state);
        }
    }
    match failure {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Watch {
    pub include: Option<String>,
    pub exclude: Option<String>,
    pub recursive: bool,
    pub ready_marker: bool,
    pub max_bytes: Option<u64>,
}
