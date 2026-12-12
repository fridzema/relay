use crate::{engine::Workflow, store::Store};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use sqlx::{Column, Row, TypeInfo, ValueRef};
use uuid::Uuid;

pub fn id() -> String {
    Uuid::new_v4().to_string()
}
pub async fn rows(s: &Store, sql: &'static str, param: Option<&str>) -> Result<Value> {
    select_rows(s, sql, param, None).await
}
pub(crate) async fn select_rows(
    s: &Store,
    sql: &'static str,
    param: Option<&str>,
    page: Option<(u32, u32)>,
) -> Result<Value> {
    let mut q = sqlx::query(sql);
    if let Some(p) = param {
        q = q.bind(p)
    }
    if let Some((limit, offset)) = page {
        q = q.bind(limit).bind(offset)
    }
    let mut out = vec![];
    for row in q.fetch_all(&s.db).await? {
        let mut v = json!({});
        for c in row.columns() {
            let n = c.name();
            let raw = row.try_get_raw(n)?;
            v[n] = if raw.is_null() {
                Value::Null
            } else if n == "paused" {
                json!(row.try_get::<bool, _>(n)?)
            } else if raw.type_info().name() == "INTEGER" {
                json!(row.try_get::<i64, _>(n)?)
            } else {
                let t = row.try_get::<String, _>(n)?;
                if matches!(n, "draft" | "definition") {
                    serde_json::from_str(&t)?
                } else {
                    json!(t)
                }
            };
        }
        out.push(v)
    }
    Ok(json!(out))
}
pub async fn save(s: &Store, key: Option<&str>, w: &Workflow) -> Result<Value> {
    ensure!(
        !w.name.trim().is_empty() && w.name.len() <= 128 && w.schema == 1,
        "Invalid name or schema"
    );
    let k = key.map(str::to_owned).unwrap_or_else(id);
    let data = serde_json::to_string(w)?;
    let revision = blake3::hash(data.as_bytes()).to_hex().to_string();
    let sql = if key.is_some() {
        "update workflows set name=?1,draft=?2 where id=?3"
    } else {
        "insert into workflows(name,draft,id) values(?1,?2,?3)"
    };
    ensure!(
        sqlx::query(sql)
            .bind(&w.name)
            .bind(data)
            .bind(&k)
            .execute(&s.db)
            .await?
            .rows_affected()
            == 1,
        "Unknown workflow"
    );
    Ok(json!({"id":k,"revision":revision}))
}
pub async fn publish(s: &Store, key: &str) -> Result<Value> {
    publish_revision(s, key, None).await
}
pub async fn publish_revision(s: &Store, key: &str, revision: Option<&str>) -> Result<Value> {
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let (data, v): (String, i64) =
        sqlx::query_as("select draft,coalesce(published,0)+1 from workflows where id=?")
            .bind(key)
            .fetch_one(&mut *tx)
            .await?;
    if let Some(expected) = revision {
        ensure!(
            blake3::hash(data.as_bytes()).to_hex().as_str() == expected,
            "Draft changed since save. Review the current draft before publishing."
        );
    }
    let w: Workflow = serde_json::from_str(&data)?;
    w.validate()?;
    sqlx::query("insert into versions(workflow,version,definition) values(?,?,?)")
        .bind(key)
        .bind(v)
        .bind(data)
        .execute(&mut *tx)
        .await?;
    sqlx::query("update workflows set published=? where id=?")
        .bind(v)
        .bind(key)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(json!({"id":key,"version":v}))
}
pub async fn inspect(s: &Store, k: &str) -> Result<Value> {
    let mut job=rows(s,"select id,workflow,version,artifact,status,attempt,error,created,updated,due from jobs where id=?",Some(k)).await?[0].take();
    ensure!(!job.is_null(), "Unknown job");
    job["steps"] = rows(
        s,
        "select * from job_steps where job=? order by rowid",
        Some(k),
    )
    .await?;
    job["outputs"]=rows(s,"SELECT o.attempt,o.node,a.id,a.name,a.size,a.checksum,r.parent,EXISTS(SELECT 1 FROM expired WHERE artifact=a.id) AS expired FROM outputs o JOIN artifacts a ON a.id=o.artifact JOIN artifact_relations r ON r.child=o.artifact WHERE o.job=? ORDER BY o.attempt,o.node,r.parent",Some(k)).await?;
    job["events"] = rows(
        s,
        "select * from job_events where job=? order by rowid",
        Some(k),
    )
    .await?;
    Ok(job)
}
pub async fn stats(s: &Store) -> Result<Value> {
    let mut v=rows(s,"select (select count(*) from workflows) workflows,(select bytes from storage_totals where id=1) bytes,(select count(*) from jobs) jobs",None).await?[0].take();
    v["free"] = json!(fs2::available_space(&s.root)?);
    v["counts"] = json!({});
    for (k, n) in
        sqlx::query_as::<_, (String, i64)>("select status,count(*) from jobs group by status")
            .fetch_all(&s.db)
            .await?
    {
        v["counts"][k] = json!(n)
    }
    Ok(v)
}

pub async fn issue_hook(s: &Store, workflow: &str) -> Result<Value> {
    let secret = format!("{}{}", id(), id());
    let hash = blake3::hash(secret.as_bytes()).to_hex().to_string();
    let key = id();
    let expires = sqlx::query_scalar::<_, i64>(
        "INSERT INTO hooks(id,workflow,hash,expires)
         SELECT ?,id,?,unixepoch()+7776000 FROM workflows
         WHERE id=? AND published IS NOT NULL RETURNING expires",
    )
    .bind(&key)
    .bind(hash)
    .bind(workflow)
    .fetch_optional(&s.db)
    .await?;
    ensure!(expires.is_some(), "Publish the workflow first");
    Ok(json!({"id":key,"token":secret,"expires":expires}))
}
pub async fn revoke_hook(s: &Store, key: &str) -> Result<Value> {
    ensure!(
        sqlx::query("DELETE FROM hooks WHERE id=?")
            .bind(key)
            .execute(&s.db)
            .await?
            .rows_affected()
            == 1,
        "Unknown webhook"
    );
    Ok(json!({"revoked":key}))
}
