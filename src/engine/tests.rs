use super::*;
use std::fs;

async fn run(w: &Workflow, dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    fs::write(dir.join("input"), data)?;
    execute(w, &dir.join("input"), name, dir, "j1", |_, _, _| async {
        Ok(())
    })
    .await
}
fn csv() -> Workflow {
    serde_yaml_ng::from_str(include_str!("../../examples/csv.yaml")).unwrap()
}
#[tokio::test]
async fn examples_and_replay() -> Result<()> {
    let d = tempfile::tempdir()?;
    let root = d.path();
    for _ in 0..2 {
        run(&csv(), root, "people.csv", b"name\nJane\n").await?;
        ensure!(
            fs::read_to_string(root.join("outbox/records/people.json"))? == r#"[{"name":"Jane"}]"#
        );
    }
    assert!(
        run(&csv(), root, "people.csv", b"name\nJim\n")
            .await
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(root.join("outbox/records/people.json"))?,
        r#"[{"name":"Jane"}]"#
    );
    let w = serde_json::from_str(include_str!("../../examples/distribute.json"))?;
    run(&w, root, "data.bin", b"data").await?;
    assert_eq!(fs::read(root.join("outbox/primary/data.bin"))?, b"data");
    assert_eq!(fs::read_dir(root.join("outbox/backup"))?.count(), 1);
    let w = serde_yaml_ng::from_str(include_str!("../../examples/route.yaml"))?;
    run(&w, root, "test.bin", b"a").await?;
    assert!(root.join("outbox/review/test.bin").is_file());
    assert!(!root.join("outbox/documents/test.bin").exists());
    Ok(())
}
#[test]
fn invalid_graphs() {
    let mut w = csv();
    w.edges.pop();
    assert!(w.validate().is_err());
    let mut w = csv();
    w.edges.push(Edge {
        from: "publish".into(),
        to: "convert".into(),
        on: success(),
    });
    assert!(w.validate().is_err());
    for folder in ["..", "/etc", "x/../../y", "x\\y", "a//b"] {
        let mut w = csv();
        w.nodes[2].config = json!({"folder":folder});
        assert!(w.validate().is_err());
    }
    let mut w = csv();
    w.nodes[0].kind = "unknown".into();
    assert!(w.validate().is_err());
}
#[tokio::test]
async fn ordered_join() -> Result<()> {
    let w = serde_json::from_value(json!({"schema":1,"name":"join","nodes":[
 {"id":"input","kind":"split"},
 {"id":"z","kind":"json"},
 {"id":"a","kind":"exists"},
 {"id":"combined","kind":"merge"},
 {"id":"out","kind":"deliver","config":{"folder":"joined"}}
 ],"edges":[{"from":"input","to":"z"},{"from":"input","to":"a"},{"from":"z","to":"combined"},{"from":"a","to":"combined"},{"from":"combined","to":"out"}]}))?;
    let d = tempfile::tempdir()?;
    run(&w, d.path(), "in.json", b"[1]").await?;
    assert_eq!(
        fs::read(d.path().join("outbox/joined/in.json"))?,
        b"[1][\n  1\n]"
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_rejected() -> Result<()> {
    let d = tempfile::tempdir()?;
    let root = d.path();
    fs::create_dir(root.join("outbox"))?;
    std::os::unix::fs::symlink(root, root.join("outbox/records"))?;
    assert!(
        run(&csv(), root, "file.csv", b"name\nJane\n")
            .await
            .is_err()
    );
    assert!(!root.join("file.json").exists());
    Ok(())
}

#[tokio::test]
async fn malicious_zip() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("../../traversal", zip::write::SimpleFileOptions::default())?;
    let data = zip.finish()?.into_inner();
    let w = serde_json::from_value(
        json!({"schema":1,"name":"unpack","nodes":[{"id":"extract","kind":"extract"}],"edges":[]}),
    )?;
    assert!(run(&w, d.path(), "file.zip", &data).await.is_err());
    Ok(())
}
#[test]
fn language_schema_matches_examples() {
    let schema: Value =
        serde_json::from_str(include_str!("../../docs/workflow.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    for w in [
        csv(),
        serde_json::from_str(include_str!("../../examples/distribute.json")).unwrap(),
        serde_yaml_ng::from_str(include_str!("../../examples/route.yaml")).unwrap(),
    ] {
        assert!(validator.is_valid(&serde_json::to_value(w).unwrap()));
    }
}
#[tokio::test]
async fn manifest_processors() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(20, 40).write_to(&mut png, image::ImageFormat::Png)?;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("file.txt", zip::write::SimpleFileOptions::default())?;
    let archive = zip.finish()?.into_inner();
    for manifest in manifests().as_array().unwrap() {
        let kind = manifest["id"].as_str().unwrap();
        // Never invoke deployment-specific commands or remote connectors in tests.
        if kind.starts_with("exec.")
            || kind.starts_with("upload.")
            || kind.starts_with("download.")
            || kind == "https"
        {
            continue;
        }
        let mut config = json!({});
        let mut input = b"hello".as_slice();
        match kind {
            "json" | "json_to_csv" => input = br#"[{"first":"example"}]"#,
            "json_schema" => {
                input = b"{}";
                config = json!({"schema":"{\"type\":\"object\"}"})
            }
            "xml" => input = b"<root><child/></root>",
            "csv" | "csv_to_json" => input = b"value\n1\n",
            "resize" | "thumbnail" | "convert" | "image_metadata" => {
                input = png.get_ref();
                if kind == "resize" {
                    config = json!({"width":12,"height":10});
                } else if kind == "convert" {
                    config = json!({"format":"jpeg"});
                }
            }
            "extract" => input = &archive,
            "condition" => config = json!({"value":"{ext}","equals":"txt"}),
            "set" => config = json!({"key":"foo","value":"bar"}),
            "deliver" => config = json!({"folder":"output"}),
            "extension" => config = json!({"extension":"txt"}),
            "pattern" => config = json!({"pattern":"*.txt"}),
            "mime" => config = json!({"mime":"text/plain"}),
            "checksum" => config = json!({"hash":blake3::hash(input).to_hex().as_str()}),
            "rename" => config = json!({"filename":"renamed.txt"}),
            "delay" => config = json!({"seconds":0}),
            _ => {}
        }
        let w = serde_json::from_value(
            json!({"schema":1,"name":"processor test","nodes":[{"id":"test","kind":kind,"config":config}],"edges":[]}),
        )?;
        run(&w, d.path(), "file.txt", input)
            .await
            .with_context(|| kind.to_owned())?;
    }
    Ok(())
}

#[tokio::test]
async fn timeout_is_retryable() -> Result<()> {
    let d = tempfile::tempdir()?;
    let w = serde_json::from_value(
        json!({"schema":1,"name":"timeout","nodes":[{"id":"test","kind":"delay","config":{"seconds":2},"timeout":1}],"edges":[]}),
    )?;
    let err = run(&w, d.path(), "x", b"x").await.unwrap_err();
    assert_eq!(
        err.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::TimedOut
    );
    Ok(())
}

/// Exhaust the 4096 directed simple graphs on four labeled vertices.
/// The independent oracle uses transitive closure, not the layer scheduler.
#[test]
fn graph_validation_matches_transitive_closure() {
    let names = ["a", "b", "c", "d"];
    let mut workflow: Workflow = serde_json::from_value(json!({
        "name":"Exhaustive graphs", "schema":1,
        "nodes":names.map(|id|json!({"id":id,"kind":"exists"})), "edges":[]
    }))
    .unwrap();
    for mask in 0u16..(1 << 12) {
        workflow.edges.clear();
        let mut paths = [[false; 4]; 4];
        let mut bit = 1;
        for (i, from) in names.iter().enumerate() {
            for (j, to) in names.iter().enumerate() {
                if i == j {
                    continue;
                }
                if mask & bit != 0 {
                    paths[i][j] = true;
                    workflow.edges.push(Edge {
                        from: from.to_string(),
                        to: to.to_string(),
                        on: "success".to_owned(),
                    });
                }
                bit <<= 1;
            }
        }
        for k in 0..4 {
            for i in 0..4 {
                for j in 0..4 {
                    paths[i][j] |= paths[i][k] && paths[k][j];
                }
            }
        }
        let acyclic = (0..4).all(|i| !paths[i][i]);
        let rooted = (0..4).any(|i| (0..4).all(|j| i == j || paths[i][j]));
        assert_eq!(
            workflow.validate().is_ok(),
            acyclic && rooted,
            "mask {mask}"
        );
    }
}

#[tokio::test]
async fn unhandled_failure_blocks_partial_join_but_drains_siblings() -> Result<()> {
    let w = serde_json::from_value(json!({"schema":1,"name":"partial","nodes":[
        {"id":"root","kind":"split"},
        {"id":"left","kind":"extension","config":{"extension":"pdf"}},
        {"id":"right","kind":"deliver","config":{"folder":"independent"}},
        {"id":"join","kind":"merge"},
        {"id":"out","kind":"deliver","config":{"folder":"joined"}}
    ],"edges":[{"from":"root","to":"left"},{"from":"root","to":"right"},{"from":"left","to":"join"},{"from":"right","to":"join"},{"from":"join","to":"out"}]}))?;
    let d = tempfile::tempdir()?;
    assert!(run(&w, d.path(), "in.txt", b"data").await.is_err());
    assert_eq!(
        fs::read(d.path().join("outbox/independent/in.txt"))?,
        b"data"
    );
    assert!(!d.path().join("outbox/joined/in.txt").exists());
    Ok(())
}

#[tokio::test]
async fn sdk_stream_and_metadata_pipeline() -> Result<()> {
    let w: Workflow = serde_yaml_ng::from_str(include_str!("../../examples/normalize.yaml"))?;
    let root = tempfile::tempdir()?;
    run(&w, root.path(), "in.txt", b"a\r\nb\rc\n").await?;
    assert_eq!(
        fs::read(root.path().join("outbox/text/3-in.txt"))?,
        b"a\nb\nc\n"
    );
    let mut invalid = w;
    invalid.nodes[0].config = json!({"style":"unknown"});
    assert!(invalid.validate().is_err());
    Ok(())
}
