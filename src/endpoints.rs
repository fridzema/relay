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
    if record.exists() {
        let receipt = tokio::fs::read_to_string(record).await?;
        ensure!(
            receipt.starts_with("HTTP 2"),
            "Uncertain delivery, inspect endpoint and receipt before retry"
        );
        return Ok(receipt);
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
    file.write_all(receipt.as_bytes())?;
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
