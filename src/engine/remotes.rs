//! Operator-selected rclone profiles. Credentials only enter child environment.
use super::*;
use std::{process::Stdio, sync::LazyLock};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};
const PROGRAM: &str = "/usr/bin/rclone";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Remote {
    kind: String,
    prefix: String,
    pickup: Option<String>,
    download: Option<String>,
    #[serde(default)]
    upload: bool,
}
impl Remote {
    fn keys(&self) -> &'static [&'static str] {
        match self.kind.as_str() {
            "sftp" => &["HOST", "USER", "KEY_FILE", "KNOWN_HOSTS_FILE", "PORT"],
            "s3" => &[
                "ACCESS_KEY_ID",
                "SECRET_ACCESS_KEY",
                "PROVIDER",
                "ENDPOINT",
                "REGION",
                "SESSION_TOKEN",
            ],
            _ => &[],
        }
    }
    fn valid(&self, alias: &str) -> bool {
        let setting = |key: &str| std::env::var(format!("RELAY_{alias}_{key}")).unwrap_or_default();
        let credential = match self.kind.as_str() {
            "sftp" => {
                ["KNOWN_HOSTS_FILE", "KEY_FILE"].iter().all(|k| {
                    let value = setting(k);
                    let p = Path::new(&value);
                    p.is_absolute() && p.is_file()
                }) && !setting("USER").is_empty()
                    && !setting("HOST").is_empty()
            }
            "s3" => {
                ["ACCESS_KEY_ID", "SECRET_ACCESS_KEY", "PROVIDER"]
                    .iter()
                    .all(|k| !setting(k).is_empty())
                    && (setting("ENDPOINT").is_empty()
                        || setting("ENDPOINT").starts_with("https://"))
            }
            _ => false,
        };
        credential
            && (2..=32).contains(&alias.len())
            && alias.bytes().all(|b| b.is_ascii_uppercase())
            && self.prefix.split('/').all(identifier)
            && self.download.as_deref().is_none_or(identifier)
            && self
                .pickup
                .as_deref()
                .is_none_or(|s| identifier(s) && !s.contains('.'))
    }
}
fn load(path: PathBuf) -> Result<BTreeMap<String, Remote>> {
    ensure!(
        path.is_absolute() && path.is_file() && path.metadata()?.len() <= 1024 * 1024,
        "invalid profile path"
    );
    let profiles: BTreeMap<String, Remote> = serde_json::from_slice(&std::fs::read(path)?)?;
    let mut folders = BTreeSet::new();
    for (alias, r) in &profiles {
        ensure!(r.valid(alias), "invalid remote");
        if let Some(folder) = &r.pickup {
            ensure!(folders.insert(folder), "duplicate pickup folder");
        }
    }
    ensure!(Path::new(PROGRAM).is_file(), "missing rclone");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            std::fs::metadata(PROGRAM)?.permissions().mode() & 0o111 != 0,
            "rclone is not executable"
        );
    }
    Ok(profiles)
}
static PROFILES: LazyLock<BTreeMap<String, Remote>> = LazyLock::new(|| {
    let Some(path) = std::env::var_os("RELAY_REMOTES") else {
        return BTreeMap::new();
    };
    load(path.into()).unwrap_or_else(|_| {
        tracing::error!("Invalid RELAY_REMOTES configuration or rclone unavailable");
        BTreeMap::new()
    })
});

pub fn imports() -> Vec<(String, String)> {
    PROFILES
        .iter()
        .filter_map(|(alias, r)| Some((r.pickup.clone()?, format!("{alias}:{}", r.prefix))))
        .collect()
}

pub fn command() -> Command {
    let mut cmd = Command::new(PROGRAM);
    cmd.env_clear()
        .args([
            "--config=/dev/null",
            "--retries=1",
            "--low-level-retries=1",
            "--timeout=60s",
            "--contimeout=15s",
        ])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if let Some(ca) = std::env::var_os("RELAY_CA_FILE") {
        cmd.env("SSL_CERT_FILE", ca);
    }
    for (alias, r) in PROFILES.iter() {
        let prefix = format!("RCLONE_CONFIG_{alias}");
        cmd.env(format!("{prefix}_TYPE"), &r.kind);
        if r.kind == "sftp" {
            cmd.env(format!("{prefix}_DISABLE_HASHCHECK"), "true");
            cmd.env(format!("{prefix}_SHELL_TYPE"), "none");
        }
        for key in r.keys() {
            if let Some(value) = std::env::var_os(format!("RELAY_{alias}_{key}")) {
                cmd.env(format!("{prefix}_{key}"), value);
            }
        }
    }
    cmd
}

pub(super) fn append(entries: &mut Vec<Value>) {
    for (alias, r) in PROFILES.iter() {
        for direction in ["upload", "download"] {
            if (direction == "upload" && r.upload)
                || (direction == "download" && r.download.is_some())
            {
                entries.push(json!({
              "id":format!("{direction}.{alias}"),"name":format!("{} {direction} · {alias}",r.kind.to_uppercase()),
              "description":"Transfer one file using a registered rclone profile.",
              "version":"1.0.0","category":"Remote","input":"file","output":"file",
              "permissions":["artifact:read","network:transfer"],"requirements":["rclone",alias],
              "schema":{"type":"object","properties":{},"additionalProperties":false}
            }));
            }
        }
    }
}

fn unavailable() -> std::io::Error {
    std::io::Error::other("remote transfer unconfirmed, check credentials, network and destination")
}

/// Validate that cat will read a single regular object, then enforce the
/// size independently while streaming, even if a remote changes concurrently.
async fn read_object(
    remote: &str,
    mut dest: Option<tokio::fs::File>,
    limit: u64,
) -> Result<String> {
    let mut stat = command()
        .args(["lsjson", "--stat", remote])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut info = Vec::new();
    stat.stdout
        .take()
        .context("missing remote metadata")?
        .take(65537)
        .read_to_end(&mut info)
        .await?;
    ensure!(info.len() <= 65536, "remote metadata exceeds limit");
    if !stat.wait().await?.success() {
        return Err(unavailable().into());
    }
    let info: Value = serde_json::from_slice(&info).map_err(|_| unavailable())?;
    let size = info["Size"].as_u64().context("remote size missing")?;
    ensure!(
        info["IsDir"] == false && size <= limit,
        "unexpected remote object type or size"
    );
    let mut child = command()
        .args(["cat", remote])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut data = child.stdout.take().context("missing remote data")?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0; 128 * 1024];
    let mut total = 0;
    loop {
        let n = data.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(total <= size, "remote data exceeded declared size");
        hasher.update(&buf[..n]);
        if let Some(f) = &mut dest {
            f.write_all(&buf[..n]).await?;
        }
    }
    if !child.wait().await?.success() || total != size {
        return Err(unavailable().into());
    }
    if let Some(f) = &mut dest {
        f.flush().await?;
    }
    Ok(hasher.finalize().to_hex().to_string())
}

async fn upload(src: &Path, remote: &str) -> Result<String> {
    let file = tokio::fs::canonicalize(src).await?;
    let status = command()
        .args([
            "copyto",
            "--immutable",
            "--ignore-existing",
            "--no-update-modtime",
        ])
        .arg(&file)
        .arg(remote)
        .stdout(Stdio::null())
        .status()
        .await?;
    if !status.success() {
        return Err(unavailable().into());
    }
    let size = tokio::fs::metadata(&file).await?.len();
    let digest = read_object(remote, None, size).await?;
    let local = tokio::task::spawn_blocking(move || -> Result<_> {
        Ok(blake3::Hasher::new()
            .update_reader(std::fs::File::open(file)?)?
            .finalize()
            .to_hex()
            .to_string())
    })
    .await??;
    ensure!(local == digest, "remote collision or checksum mismatch");
    Ok(digest)
}

pub(super) async fn transfer(
    direction: &str,
    alias: &str,
    node: &str,
    job: &str,
    mut a: Artifact,
    dir: &Path,
) -> Result<(Artifact, String)> {
    let r = PROFILES.get(alias).context("unavailable remote")?;
    if direction == "upload" {
        ensure!(
            r.upload && identifier(job) && identifier(node) && identifier(&a.name),
            "invalid upload profile or key"
        );
        let key = format!("{job}/{node}/{}", a.name);
        let remote = format!("{alias}:{}/{key}", r.prefix);
        let digest = upload(&a.path, &remote).await?;
        return Ok((a, format!("{alias} · {key} · BLAKE3 {digest}")));
    }
    let file = r.download.as_deref().context("missing download object")?;
    let remote = format!("{alias}:{}/{file}", r.prefix);
    a.path = dir.join(uuid::Uuid::new_v4().to_string());
    let f = tokio::fs::File::create_new(&a.path).await?;
    let hash = read_object(&remote, Some(f), 512 * 1024 * 1024).await?;
    a.name = file.to_owned();
    Ok((a, format!("{alias} · {file} · BLAKE3 {hash}")))
}

#[tokio::test]
async fn local_rclone_roundtrip() -> Result<()> {
    if !Path::new(PROGRAM).is_file() {
        eprintln!("rclone not installed, remote processors unavailable");
        return Ok(());
    }
    let root = tempfile::tempdir()?;
    let src = root.path().join("input");
    let target = root.path().join("target");
    let remote = format!(":local:{}/job/node/data.txt", root.path().display());
    tokio::fs::write(&src, b"content").await?;
    let digest = upload(&src, &remote).await?;
    assert_eq!(digest, upload(&src, &remote).await?);
    tokio::fs::write(&src, b"changed").await?;
    assert!(upload(&src, &remote).await.is_err());
    assert!(read_object(&remote, None, 2).await.is_err());
    let dest = tokio::fs::File::create_new(&target).await?;
    assert_eq!(digest, read_object(&remote, Some(dest), 100).await?);
    assert_eq!(tokio::fs::read(target).await?, b"content");
    Ok(())
}
