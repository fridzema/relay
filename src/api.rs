use crate::{engine, platform::*, store::Store};
use anyhow::{Result, bail, ensure};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Query, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response, Sse, sse::Event},
};
use futures_util::TryStreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio_util::io::{ReaderStream, StreamReader};
#[derive(rust_embed::RustEmbed)]
#[folder = "web/dist"]
struct Assets;
pub fn router(s: Store) -> Router {
    Router::new().fallback(entry).with_state(s)
}
fn error(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({"error":msg}))).into_response()
}
async fn entry(
    State(s): State<Store>,
    Query(q): Query<HashMap<String, String>>,
    r: Request,
) -> Response {
    let mut response = match handle(s, q, r).await {
        Ok(r) => r,
        Err(e) => {
            if matches!(
                e.downcast_ref::<sqlx::Error>(),
                Some(sqlx::Error::RowNotFound)
            ) {
                error(StatusCode::NOT_FOUND, "Record not found")
            } else if e.is::<sqlx::Error>() || e.is::<std::io::Error>() {
                tracing::warn!("Storage request failed");
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Storage operation failed",
                )
            } else {
                error(StatusCode::BAD_REQUEST, &e.to_string())
            }
        }
    };
    let h = response.headers_mut();
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("cache-control", "no-store".parse().unwrap());
    h.insert("content-security-policy","default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; frame-ancestors 'none'; base-uri 'none'".parse().unwrap());
    h.insert("x-request-id", id().parse().unwrap());
    response
}
fn reply(v: Value) -> Result<Response> {
    Ok(Json(v).into_response())
}
async fn parse<T: serde::de::DeserializeOwned>(r: Request) -> Result<T> {
    ensure!(
        r.headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|h| h.as_bytes().starts_with(b"application/json")),
        "Expected JSON"
    );
    let data = to_bytes(r.into_body(), 1024 * 1024).await?;
    Ok(serde_json::from_slice(&data)?)
}
async fn handle(s: Store, q: HashMap<String, String>, r: Request) -> Result<Response> {
    let path = r.uri().path().to_owned();
    let Some(route) = path.strip_prefix("/api/v1/") else {
        let file = path.trim_start_matches('/');
        let (name, a) = if let Some(a) = Assets::get(file) {
            (file, a)
        } else if let Some(a) = Assets::get("index.html") {
            ("index.html", a)
        } else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        return Ok((
            [(
                header::CONTENT_TYPE,
                mime_guess::from_path(name)
                    .first_or_octet_stream()
                    .to_string(),
            )],
            a.data.into_owned(),
        )
            .into_response());
    };
    let m = r.method().to_string();
    let parts = route.split('/').collect::<Vec<_>>();
    let key = (m.as_str(), parts.as_slice());
    if route == "openapi.json" && m == "GET" {
        return reply(crate::openapi::document());
    }
    if route == "setup" && m == "POST" {
        let host = r
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<axum::http::uri::Authority>().ok());
        ensure!(
            host.is_some_and(|h| matches!(h.host(), "localhost" | "127.0.0.1" | "[::1]")),
            "Complete setup via localhost"
        );
    }
    if key == ("GET", &["health"][..]) || key == ("GET", &["ready"][..]) {
        sqlx::query("select 1").execute(&s.db).await?;
        return reply(json!({"ok":true}));
    }
    if key == ("GET", &["setup"][..]) {
        return reply(
            json!({"required":sqlx::query_scalar::<_,i64>("select count(*) from users").fetch_one(&s.db).await?==0}),
        );
    }
    if matches!(key, ("POST", ["setup" | "login"])) {
        return auth(&s, route, r, "").await;
    }
    let token = r
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    let hash = digest(token);
    if let ("POST", ["hooks", hook]) = key {
        let target = sqlx::query_scalar::<_, String>(
            "SELECT workflow FROM hooks WHERE id=? AND hash=? AND expires>unixepoch()",
        )
        .bind(hook)
        .bind(&hash)
        .fetch_optional(&s.db)
        .await?;
        let Some(target) = target else {
            return Ok(error(
                StatusCode::UNAUTHORIZED,
                "Invalid webhook credential",
            ));
        };
        audit(&s, &format!("hook/{hook}"), "upload").await?;
        return upload(&s, &target, hook, q, r).await;
    }
    let Some((user,role))=sqlx::query_as::<_,(String,String)>("select username,role from sessions join users using(username) where hash=? and expires>unixepoch() and enabled=1").bind(&hash).fetch_optional(&s.db).await? else{return Ok(error(StatusCode::UNAUTHORIZED,"Sign in required"))};
    if role != "admin"
        && (m != "GET" && route != "logout"
            || matches!(
                parts.first(),
                Some(
                    &"backups"
                        | &"hooks"
                        | &"credentials"
                        | &"users"
                        | &"audit"
                        | &"artifacts"
                        | &"workflows"
                )
            ))
    {
        return Ok(error(
            StatusCode::FORBIDDEN,
            "Administrator access required",
        ));
    }
    if m != "GET" {
        audit(
            &s,
            &user,
            &format!(
                "{} {}",
                m,
                parts
                    .iter()
                    .map(|x| if x.len() > 30 { "#" } else { x })
                    .collect::<Vec<_>>()
                    .join("/")
            ),
        )
        .await?;
    }
    let limit = q
        .get("limit")
        .and_then(|x| x.parse::<u32>().ok())
        .unwrap_or(100)
        .min(500);
    let offset = q
        .get("offset")
        .and_then(|x| x.parse::<u32>().ok())
        .unwrap_or_default();
    let value = match key {
        ("GET", ["backups"]) => crate::backup::inventory(&s).await?,
        ("POST", ["backups"]) => crate::backup::online(&s, None).await?,
        ("POST", ["backups", k, "restore"]) => crate::backup::online(&s, Some(k)).await?,
        ("GET", ["hooks"]) => {
            rows(
                &s,
                "SELECT id,workflow,created,expires FROM hooks ORDER BY created DESC",
                None,
            )
            .await?
        }
        ("POST", ["workflows", k, "hooks"]) => issue_hook(&s, k).await?,
        ("DELETE", ["hooks", k]) => revoke_hook(&s, k).await?,
        ("GET", ["credentials"]) => crate::endpoints::list(&s.root),
        ("POST", ["credentials"]) => {
            let secret = parse(r).await?;
            let _guard = s
                .maintenance
                .try_read()
                .map_err(|_| anyhow::anyhow!("Maintenance in progress"))?;
            crate::endpoints::save(&s.root, secret)?;
            json!({})
        }
        ("POST", ["logout"]) => {
            sqlx::query("delete from sessions where hash=?")
                .bind(hash)
                .execute(&s.db)
                .await?;
            json!({})
        }
        ("POST", ["users"]) => return auth(&s, route, r, &hash).await,
        ("POST", ["users", "access"]) => return auth(&s, route, r, &hash).await,
        (
            "GET",
            [resource @ ("workflows" | "jobs" | "artifacts" | "users" | "sources" | "audit")],
        ) => {
            let filter = q
                .get("status")
                .filter(|_| *resource == "jobs")
                .map(String::as_str);
            let sql = match *resource {
                "users" => {
                    "select username,role,enabled,revision from users order by rowid desc limit ? offset ?"
                }
                "jobs" if filter.is_some() => {
                    "select id,workflow,version,artifact,status,attempt,error,created,updated,due from jobs where status=? order by rowid desc limit ? offset ?"
                }
                "jobs" => {
                    "select id,workflow,version,artifact,status,attempt,error,created,updated,due from jobs order by rowid desc limit ? offset ?"
                }
                "artifacts" => {
                    "select * from artifacts where id not in(select artifact from expired) order by rowid desc limit ? offset ?"
                }
                "audit" => "select * from audit order by rowid desc limit ? offset ?",
                "sources" => "select * from sources order by rowid desc limit ? offset ?",
                _ => "select * from workflows order by rowid desc limit ? offset ?",
            };
            select_rows(&s, sql, filter, Some((limit, offset))).await?
        }
        ("GET", ["stats"]) => stats(&s).await?,
        ("GET", ["processors"]) => engine::manifests(),
        ("POST", ["workflows", "validate"]) => {
            parse::<engine::Workflow>(r).await?.validate()?;
            json!({"valid":true})
        }
        ("POST", ["workflows"]) => save(&s, None, &parse(r).await?).await?,
        ("PUT", ["workflows", k]) => save(&s, Some(k), &parse(r).await?).await?,
        ("GET", ["workflows", k, "versions"]) => {
            rows(
                &s,
                "select version,definition from versions where workflow=? order by version desc",
                Some(k),
            )
            .await?
        }
        ("POST", ["workflows", k, "publish"]) => {
            publish_revision(&s, k, q.get("revision").map(String::as_str)).await?
        }
        ("POST", ["workflows", k, "pause"]) => {
            json!({"paused":sqlx::query_scalar::<_,bool>("update workflows set paused=1-paused where id=? returning paused").bind(k).fetch_one(&s.db).await?})
        }
        ("POST", ["workflows", k, "run"]) => {
            return upload(&s, k, "api", q, r).await;
        }
        ("GET", ["jobs", k]) => inspect(&s, k).await?,
        ("POST", ["jobs", k, a @ ("retry" | "cancel")]) => {
            s.action(k, a).await?;
            json!({})
        }
        ("GET", ["artifacts", k]) => {
            let file: String = sqlx::query_scalar("select id from retained where id=?")
                .bind(k)
                .fetch_one(&s.db)
                .await?;
            let f = tokio::fs::File::open(s.root.join("artifacts").join(file)).await?;
            return Ok((
                [
                    (header::CONTENT_DISPOSITION, "attachment"),
                    (header::CONTENT_TYPE, "application/octet-stream"),
                ],
                Body::from_stream(ReaderStream::new(f)),
            )
                .into_response());
        }
        ("GET", ["metrics"]) => {
            let v = stats(&s).await?;
            return Ok(format!(
                "relay_jobs {}\nrelay_artifact_bytes {}\nrelay_disk_free_bytes {}\n",
                v["jobs"], v["bytes"], v["free"]
            )
            .into_response());
        }
        ("GET", ["events"]) => {
            let stream = async_stream::stream! {
            for _ in 0..300{
            if !matches!(sqlx::query_scalar::<_,i64>("select 1 from sessions where hash=? and expires>unixepoch()").bind(&hash).fetch_optional(&s.db).await,Ok(Some(_))){break}
            let Ok(v)=stats(&s).await else{break};
            yield Ok::<_,std::convert::Infallible>(Event::default().data(v.to_string()));
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            };
            return Ok(Sse::new(stream).into_response());
        }
        _ => return Ok(error(StatusCode::NOT_FOUND, "Unknown endpoint")),
    };
    reply(value)
}
fn digest(t: &str) -> String {
    blake3::hash(t.as_bytes()).to_hex().to_string()
}
async fn audit(s: &Store, u: &str, a: &str) -> Result<()> {
    sqlx::query("insert into audit(username,action) values(?,?)")
        .bind(u)
        .bind(a)
        .execute(&s.db)
        .await?;
    Ok(())
}
#[derive(serde::Deserialize)]
struct Credentials {
    username: String,
    #[serde(default)]
    password: String,
    role: Option<String>,
    enabled: Option<bool>,
    revision: Option<i64>,
}
async fn auth(s: &Store, route: &str, r: Request, actor: &str) -> Result<Response> {
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let Ok(guard) = LIMIT.try_acquire() else {
        return Ok(error(StatusCode::TOO_MANY_REQUESTS, "Try again later"));
    };
    let Credentials {
        username,
        password,
        role,
        enabled,
        revision,
    } = parse(r).await?;
    ensure!(
        (1..=64).contains(&username.len())
            && username
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.@-".contains(&c)),
        "Invalid username"
    );
    let update = route == "users/access";
    ensure!(
        (update && password.is_empty()) || (12..=256).contains(&password.len()),
        "Password must contain 12–256 bytes"
    );
    let (role, revision) = if route == "login" {
        let found = sqlx::query_as::<_, (String, String, i64)>(
            "select password,role,revision from users where username=? and enabled=1",
        )
        .bind(&username)
        .fetch_optional(&s.db)
        .await?;
        let verified = tokio::task::spawn_blocking(move || {
            let (h, role, revision) = found?;
            Argon2::default()
                .verify_password(password.as_bytes(), &PasswordHash::new(&h).ok()?)
                .ok()?;
            Some((role, revision))
        })
        .await?;
        let Some(role) = verified else {
            tokio::time::sleep(std::time::Duration::from_millis(450)).await;
            return Ok(error(StatusCode::UNAUTHORIZED, "Invalid credentials"));
        };
        role
    } else {
        let role = if route == "setup" {
            "admin".to_owned()
        } else {
            role.unwrap_or_default()
        };
        ensure!(matches!(role.as_str(), "admin" | "viewer"), "Invalid role");
        let hashed = if password.is_empty() {
            None
        } else {
            Some(
                tokio::task::spawn_blocking(move || -> Result<String> {
                    let salt = SaltString::encode_b64(uuid::Uuid::new_v4().as_bytes())?;
                    Ok(Argon2::default()
                        .hash_password(password.as_bytes(), &salt)?
                        .to_string())
                })
                .await??,
            )
        };
        if update {
            let enabled = enabled.ok_or_else(|| anyhow::anyhow!("Missing enabled flag"))?;
            // Check the actor in the same statement so concurrent admins cannot lock each other out.
            let mut tx = s.db.begin().await?;
            let changed=sqlx::query("UPDATE users SET enabled=?,role=?,password=coalesce(?,password)
                WHERE username=? AND revision=? AND EXISTS(
                  SELECT 1 FROM sessions s JOIN users a ON a.username=s.username
                  WHERE s.hash=? AND s.expires>unixepoch() AND a.enabled=1 AND a.role='admin' AND a.username<>users.username)")
                .bind(enabled).bind(role).bind(hashed).bind(&username).bind(revision).bind(actor)
                .execute(&mut *tx).await?;
            ensure!(
                changed.rows_affected() == 1,
                "Cannot change your own account or an outdated account. Refresh users."
            );
            sqlx::query(
                "insert into audit(username,action) select username,? from sessions where hash=?",
            )
            .bind(format!("changed access for {username}"))
            .bind(actor)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return reply(json!({"username":username}));
        }
        let result = sqlx::query(
            "insert or ignore into users(username,password,role) select ?,?,? where
             exists(select 1 from sessions join users using(username) where hash=? and expires>unixepoch() and role='admin' and enabled=1)
             or not exists(select 1 from users)",
        )
        .bind(&username)
        .bind(hashed)
        .bind(&role)
        .bind(actor)
        .execute(&s.db)
        .await?;
        if result.rows_affected() != 1 {
            bail!("Already configured or duplicate user")
        }
        if route == "users" {
            return reply(json!({"username":username,"role":role}));
        }
        (role, 0)
    };
    drop(guard);
    let token = format!("{}{}", id(), id());
    sqlx::query("delete from sessions where expires<=unixepoch()")
        .execute(&s.db)
        .await?;
    let issued=sqlx::query("insert into sessions select ?,username,unixepoch()+28800 from users where username=? and revision=? and enabled=1")
        .bind(digest(&token))
        .bind(&username).bind(revision)
        .execute(&s.db)
        .await?;
    if issued.rows_affected() != 1 {
        return Ok(error(StatusCode::UNAUTHORIZED, "Account changed"));
    }
    audit(s, &username, route).await?;
    reply(json!({"token":token,"role":role}))
}

async fn upload(
    s: &Store,
    k: &str,
    scope: &str,
    q: HashMap<String, String>,
    r: Request,
) -> Result<Response> {
    let name = q.get("name").ok_or(anyhow::anyhow!("Filename required"))?;
    let idem = r
        .headers()
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|x| format!("{scope}:{x}"));
    let reader = StreamReader::new(
        r.into_body()
            .into_data_stream()
            .map_err(std::io::Error::other),
    );
    reply(json!({"id":s.ingest(k,name,reader,idem).await?}))
}
