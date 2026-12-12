//! Deployment-admin registered command profiles. No workflow strings become argv.
use super::*;
use std::{process::Stdio, sync::LazyLock};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Tool {
    program: PathBuf,
    args: Vec<String>,
    #[serde(default)]
    env: Vec<String>,
    output: Option<String>,
    #[serde(default)]
    capture: bool,
    #[serde(default = "timeout")]
    timeout: u64,
}

impl Tool {
    fn available(&self) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if !self
                .program
                .metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
            {
                return false;
            }
        }
        cfg!(unix)
            && self.program.is_absolute()
            && self.program.is_file()
            && self.args.len() <= 128
            && self
                .args
                .iter()
                .all(|a| a.len() <= 4096 && !a.contains('\0'))
            && self
                .env
                .iter()
                .all(|e| identifier(e) && std::env::var_os(e).is_some())
            && (self.env.is_empty() || !self.capture)
            && self
                .output
                .as_deref()
                .is_none_or(|s| safe_name(s).is_ok() && !s.starts_with("input-"))
            && (1..=86400).contains(&self.timeout)
    }
}

fn profiles(path: PathBuf) -> Result<BTreeMap<String, Tool>> {
    ensure!(
        path.is_absolute() && path.is_file() && path.metadata()?.len() <= 1024 * 1024,
        "invalid tool configuration"
    );
    let mut entries: BTreeMap<String, Tool> = serde_json::from_slice(&std::fs::read(path)?)?;
    entries.retain(|id, t| {
        let valid = identifier(id) && t.available();
        if !valid {
            tracing::warn!(
                "Command profile unavailable, check path, arguments, environment and permissions"
            );
        }
        valid
    });
    Ok(entries)
}

static TOOLS: LazyLock<BTreeMap<String, Tool>> = LazyLock::new(|| {
    let Some(path) = std::env::var_os("RELAY_TOOLS") else {
        return BTreeMap::new();
    };
    profiles(path.into()).unwrap_or_else(|_| {
        tracing::error!("RELAY_TOOLS could not be loaded. Command processors unavailable");
        BTreeMap::new()
    })
});
pub(super) fn find(kind: &str) -> Option<&'static Tool> {
    TOOLS.get(kind.strip_prefix("exec.")?)
}
pub(super) fn append(entries: &mut Vec<Value>) {
    for alias in TOOLS.keys() {
        entries.push(json!({
            "id":format!("exec.{alias}"),"name":alias,"description":"Run an administrator-registered command profile.",
            "version":"1.0.0","category":"External","input":"file","output":"file",
            "permissions":["artifact:read","process:execute"],"requirements":[alias],
            "schema":{"type":"object","properties":{},"additionalProperties":false}
        }));
    }
}

async fn drain(mut stream: impl AsyncRead + Unpin, capture: bool) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if capture {
            bytes.extend_from_slice(&buf[..n.min(2048 - bytes.len())]);
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(unix)]
struct Group(Option<rustix::process::Pid>);
#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            use rustix::process::{Signal, kill_process_group};
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }
}

pub(super) async fn run(
    tool: &Tool,
    inputs: Vec<Artifact>,
    dir: &Path,
) -> Result<(Artifact, String)> {
    ensure!(tool.available(), "command profile unavailable");
    let workspace = dir.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&workspace).await?;
    let mut a = inputs[0].clone();
    let mut names = vec![];
    for (i, input) in inputs.iter().enumerate() {
        let name = format!("input-{i}");
        fs::copy(&input.path, workspace.join(&name)).await?;
        names.push(name);
    }
    let mut command = Command::new(&tool.program);
    command
        .current_dir(&workspace)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    for key in &tool.env {
        command.env(
            key,
            std::env::var_os(key).context("command environment unavailable")?,
        );
    }
    for arg in &tool.args {
        match arg.as_str() {
            "{input}" => command.arg(&names[0]),
            "{inputs}" => command.args(&names),
            _ => command.arg(arg),
        };
    }
    let execution = async {
        let mut child = command.spawn()?;
        #[cfg(unix)]
        let mut group = Group(
            child
                .id()
                .and_then(|id| rustix::process::Pid::from_raw(id as i32)),
        );
        // Keep the child unreaped until its output pipes close, so its PID
        // cannot be reused while the process group cancellation guard is active.
        let (stdout, stderr) = tokio::try_join!(
            drain(child.stdout.take().context("missing stdout")?, tool.capture),
            drain(child.stderr.take().context("missing stderr")?, tool.capture)
        )?;
        let status = child.wait().await?;
        #[cfg(unix)]
        {
            group.0 = None;
        }
        let receipt = json!({"exit":status.code(),"stdout":stdout,"stderr":stderr}).to_string();
        ensure!(status.success(), "{receipt}");
        Ok::<_, anyhow::Error>(receipt)
    };
    let receipt = tokio::time::timeout(Duration::from_secs(tool.timeout), execution)
        .await
        .map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::TimedOut, "process deadline exceeded")
        })??;
    if let Some(file) = &tool.output {
        let output = workspace.join(file);
        let meta = fs::symlink_metadata(&output).await?;
        ensure!(
            meta.is_file() && meta.len() <= 512 * 1024 * 1024,
            "invalid process output"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.nlink() == 1, "unexpected output link");
        }
        a.path = output;
        a.name = file.clone();
    }
    Ok((a, receipt))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    async fn input(root: &Path, bytes: &[u8]) -> Result<Artifact> {
        let path = root.join("original");
        fs::write(&path, bytes).await?;
        Ok(Artifact {
            path,
            name: "untrusted; $(ignored)".into(),
            vars: BTreeMap::new(),
        })
    }

    #[tokio::test]
    async fn registered_command() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path();
        let a = input(root, b"original").await?;
        let cfg = root.join("tools.json");
        fs::write(
            &cfg,
            serde_json::to_vec(&json!({
               "copy":{"program":"/bin/cp","args":["{input}","result"],"output":"result"},
               "bad":{"program":"/bin/cp","args":[],"output":"../escape"},
               "missing":{"program":"/no/such/tool","args":[]},
               "relative":{"program":"cp","args":[]},
               "link":{"program":"/bin/ln","args":["-s","{input}","result"],"output":"result"},
               "wait":{"program":"/bin/sleep","args":["30"],"timeout":1},
               "verbose":{"program":"/usr/bin/seq","args":["100000"],"capture":true},
               "nonzero":{"program":"/bin/false","args":[]}
            }))?,
        )
        .await?;
        let profiles = profiles(cfg)?;
        assert_eq!(profiles.len(), 5);
        let (out, detail) = run(&profiles["copy"], vec![a.clone()], root).await?;
        assert_eq!(fs::read(out.path).await?, b"original");
        assert_eq!(serde_json::from_str::<Value>(&detail)?["exit"], 0);
        let (_, detail) = run(&profiles["verbose"], vec![a.clone()], root).await?;
        assert_eq!(
            serde_json::from_str::<Value>(&detail)?["stdout"]
                .as_str()
                .unwrap()
                .len(),
            2048
        );
        for id in ["link", "nonzero"] {
            assert!(run(&profiles[id], vec![a.clone()], root).await.is_err());
        }
        let err = run(&profiles["wait"], vec![a], root)
            .await
            .err()
            .context("unexpected success")?;
        assert_eq!(
            err.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::TimedOut
        );
        Ok(())
    }

    #[tokio::test]
    async fn poppler_profiles() -> Result<()> {
        let p =
            profiles(Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/poppler-tools.json"))?;
        if p.len() != 3 {
            eprintln!("Poppler suite unavailable, PDF processors excluded");
            return Ok(());
        }
        // Generate a minimal single page document with a valid cross-reference table.
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = String::from("0000000000 65535 f \n");
        for (i, obj) in [
            "/Type /Catalog /Pages 2 0 R",
            "/Type /Pages /Kids [3 0 R] /Count 1",
            "/Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Resources <<>>",
        ]
        .iter()
        .enumerate()
        {
            offsets.push_str(&format!("{:010} 00000 n \n", pdf.len()));
            pdf.push_str(&format!("{} 0 obj\n<<{obj}>>\nendobj\n", i + 1));
        }
        pdf.push_str(&format!(
            "xref\n0 4\n{offsets}trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            pdf.len()
        ));
        let d = tempfile::tempdir()?;
        let root = d.path();
        let a = input(root, pdf.as_bytes()).await?;
        let (merged, _) = run(&p["pdf_merge_v1"], vec![a.clone(), a], root).await?;
        let (first, _) = run(&p["pdf_first_page_v1"], vec![merged.clone()], root).await?;
        for (doc, pages) in [(merged, "2"), (first, "1")] {
            let (_, info) = run(&p["pdf_info_v1"], vec![doc], root).await?;
            let result: Value = serde_json::from_str(&info)?;
            assert!(result["stdout"].as_str().unwrap().lines().any(|line| {
                line.strip_prefix("Pages:")
                    .is_some_and(|s| s.trim() == pages)
            }));
        }
        Ok(())
    }
}
