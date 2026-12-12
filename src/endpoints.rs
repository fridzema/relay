//! Operator-provisioned destinations. Workflows cannot choose a URL.
use anyhow::{Context, Result, ensure};
use chacha20poly1305::{
    AeadCore, KeyInit, XChaCha20Poly1305 as Cipher,
    aead::{Aead, OsRng, Payload},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Write, path::Path, sync::OnceLock};
use tokio_util::io::ReaderStream;
struct Targets {
    urls: BTreeMap<String, reqwest::Url>,
    cipher: Cipher,
}
static TARGETS: OnceLock<Targets> = OnceLock::new();
pub fn configure() -> Result<()> {
    let Some(file) = std::env::var_os("RELAY_ENDPOINTS") else {
        return Ok(());
    };
    let raw: BTreeMap<String, String> = serde_json::from_slice(&fs::read(file)?)?;
    let mut urls = BTreeMap::new();
    for (name, url) in raw {
        ensure!(
            (1..=64).contains(&name.len())
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "Invalid endpoint label"
        );
        let u = reqwest::Url::parse(&url)?;
        ensure!(
            u.scheme() == "https"
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none(),
            "Expected HTTPS endpoint without embedded secrets"
        );
        urls.insert(name, u);
    }
    let key = fs::read(std::env::var_os("RELAY_KEY_FILE").context("Missing RELAY_KEY_FILE")?)?;
    let cipher =
        Cipher::new_from_slice(&key).map_err(|_| anyhow::anyhow!("Expected 32 byte master key"))?;
    TARGETS
        .set(Targets { urls, cipher })
        .map_err(|_| anyhow::anyhow!("Already configured"))
}
pub fn append(entries: &mut Vec<Value>) {
    if let Some(t) = TARGETS.get().filter(|t| !t.urls.is_empty()) {
        let names = t.urls.keys().collect::<Vec<_>>();
        entries.push(json!({"id":"https","name":"HTTPS delivery","description":"POST file bytes to a registered endpoint","category":"Destinations","version":"1.0.0","permissions":["artifact:read","network:post"],"input":"file","output":"file","requirements":["RELAY_ENDPOINTS","RELAY_KEY_FILE","bearer token"],"schema":{"type":"object","properties":{"endpoint":{"type":"string","enum":names,"default":names[0]}},"required":["endpoint"],"additionalProperties":false}}))
    }
}
pub fn list(root: &Path) -> Value {
    let mut values = vec![];
    if let Some(t) = TARGETS.get() {
        for name in t.urls.keys() {
            values.push(
                json!({"name":name,"configured":root.join("credentials").join(name).is_file()}),
            )
        }
    }
    json!(values)
}
#[derive(serde::Deserialize)]
pub struct Secret {
    name: String,
    secret: String,
}
fn seal(c: &Cipher, url: &str, secret: &[u8]) -> Result<Vec<u8>> {
    let nonce = Cipher::generate_nonce(&mut OsRng);
    let mut bytes = nonce.to_vec();
    bytes.extend(
        c.encrypt(
            &nonce,
            Payload {
                msg: secret,
                aad: url.as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("Encryption failed"))?,
    );
    Ok(bytes)
}
fn unseal(c: &Cipher, url: &str, data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() > 24, "Truncated credential");
    c.decrypt(
        data[..24].into(),
        Payload {
            msg: &data[24..],
            aad: url.as_bytes(),
        },
    )
    .map_err(|_| anyhow::anyhow!("Credential verification failed"))
}
pub fn save(root: &Path, Secret { name, secret }: Secret) -> Result<()> {
    let t = TARGETS.get().context("No endpoints")?;
    let url = t.urls.get(&name).context("Unknown endpoint")?;
    ensure!(
        (1..=4096).contains(&secret.len()) && secret.bytes().all(|b| b.is_ascii_graphic()),
        "Invalid token"
    );
    let dir = root.join("credentials");
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(&seal(&t.cipher, url.as_str(), secret.as_bytes())?)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(name))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}
// A manual retry may regenerate different bytes or use an edited endpoint
// profile. Never reuse an earlier success for either of those operations.
async fn delivery_binding(key: &str, url: &str, path: &Path) -> Result<String> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
    let mut buf = vec![0; 256 * 1024];
    let mut digest = blake3::Hasher::new();
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    Ok(serde_json::to_string(&(
        "relay-https-receipt-v1",
        key,
        url,
        digest.finalize().to_hex().as_str(),
    ))?)
}

fn verified_receipt(cipher: &Cipher, binding: &str, data: &[u8]) -> Result<String> {
    let bytes=unseal(cipher,binding,data).map_err(|_|anyhow::anyhow!("Uncertain delivery or changed endpoint or payload. Reconcile the receipt before retrying."))?;
    let receipt = String::from_utf8(bytes)?;
    ensure!(receipt.starts_with("HTTP 2"), "Invalid HTTPS receipt");
    Ok(receipt)
}

pub async fn post(root: &Path, name: &str, path: &Path, job: &str, node: &str) -> Result<String> {
    let t = TARGETS.get().context("No endpoints")?;
    let url = t.urls.get(name).context("Unknown endpoint")?;
    let data = tokio::fs::read(root.join("credentials").join(name))
        .await
        .context("Missing credential")?;
    let token = unseal(&t.cipher, url.as_str(), &data)?;
    let key = blake3::hash(format!("{job}:{node}").as_bytes())
        .to_hex()
        .to_string();
    let dir = root.join("receipts");
    let record = dir.join(&key);
    let binding = delivery_binding(&key, url.as_str(), path).await?;
    if record.try_exists()? {
        let receipt = tokio::fs::read(&record).await?;
        return verified_receipt(&t.cipher, &binding, &receipt);
    }
    let mut builder = reqwest::Client::builder();
    if let Some(file) = std::env::var_os("RELAY_CA_FILE") {
        let ca = reqwest::Certificate::from_pem(&tokio::fs::read(file).await?)?;
        builder = builder.add_root_certificate(ca);
    }
    let client = builder
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let f = tokio::fs::File::open(path).await?;
    let request = client
        .post(url.clone())
        .bearer_auth(std::str::from_utf8(&token)?)
        .header("Idempotency-Key", &key)
        .header("Content-Type", "application/octet-stream")
        .header("Content-Length", f.metadata().await?.len())
        .body(reqwest::Body::wrap_stream(ReaderStream::new(f)));
    fs::File::create_new(&record)?.sync_all()?;
    fs::File::open(&dir)?.sync_all()?;
    let status = request
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("Uncertain delivery, inspect endpoint receipt"))?
        .status();
    ensure!(
        status.is_success(),
        "HTTP {} requires reconciliation",
        status.as_u16()
    );
    let receipt = format!("HTTP {} · {key}", status.as_u16());
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(&seal(&t.cipher, &binding, receipt.as_bytes())?)?;
    file.as_file().sync_all()?;
    file.persist(record)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(receipt)
}
#[test]
fn encrypted_tokens_bound_to_endpoint() {
    let c = Cipher::new(&[4; 32].into());
    let mut data = seal(&c, "a", b"example").unwrap();
    assert_eq!(unseal(&c, "a", &data).unwrap(), b"example");
    assert!(unseal(&c, "b", &data).is_err());
    data[0] ^= 1;
    assert!(unseal(&c, "a", &data).is_err());
}

#[tokio::test]
async fn receipt_requires_original_key_endpoint_and_bytes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("input");
    tokio::fs::write(&path, b"first").await?;
    let cipher = Cipher::new(&[2; 32].into());
    let binding = delivery_binding("job-key", "https://example.test/a", &path).await?;
    let receipt = seal(&cipher, &binding, b"HTTP 201")?;
    assert_eq!(verified_receipt(&cipher, &binding, &receipt)?, "HTTP 201");
    assert!(verified_receipt(&cipher, &binding, b"HTTP 201").is_err());
    assert!(verified_receipt(&cipher, &binding, b"").is_err());
    for (key, url) in [
        ("job-key", "https://example.test/b"),
        ("other", "https://example.test/a"),
    ] {
        let changed = delivery_binding(key, url, &path).await?;
        assert!(verified_receipt(&cipher, &changed, &receipt).is_err());
    }
    tokio::fs::write(&path, b"other").await?;
    let changed = delivery_binding("job-key", "https://example.test/a", &path).await?;
    assert!(verified_receipt(&cipher, &changed, &receipt).is_err());
    Ok(())
}
