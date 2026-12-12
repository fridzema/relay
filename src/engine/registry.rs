use super::*;
use std::sync::LazyLock;

fn catalogue() -> Value {
    let mut entries = vec![];
    let mut add = |id: &str,
                   name: &str,
                   category: &str,
                   description: &str,
                   properties: Value,
                   required: &[&str]| {
        let permissions = if id == "deliver" {
            vec!["artifact:read", "outbox:write"]
        } else {
            vec!["artifact:read", "scratch:write"]
        };
        entries.push(json!({"id":id,"name":name,"category":category,"description":description,"version":"1.0.0","input":"file","output":"file","permissions":permissions,"requirements":[],"schema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}));
    };
    let string = |s: &str| json!({"type":"string","minLength":1,"maxLength":240,"default":s});
    let number = |x: u64| json!({"type":"integer","minimum":0,"default":x});
    add(
        "deliver",
        "Local delivery",
        "Destinations",
        "Publish a verified copy under outbox.",
        json!({"folder":string("done"),"filename":string("{name}"),"overwrite":{"type":"boolean","default":false}}),
        &["folder"],
    );
    add(
        "rename",
        "Rename",
        "Files",
        "Set the downstream filename using a template.",
        json!({"filename":string("{stem}.txt")}),
        &["filename"],
    );
    add(
        "copy",
        "Copy",
        "Files",
        "Copy the input to a new working file and verify its digest.",
        json!({}),
        &[],
    );
    add(
        "archive",
        "Create ZIP",
        "Files",
        "Archive one file in a ZIP.",
        json!({}),
        &[],
    );
    add(
        "extract",
        "Extract ZIP",
        "Files",
        "Extract one regular file of up to 32 MiB.",
        json!({}),
        &[],
    );
    add(
        "exists",
        "File exists",
        "Validation",
        "Require a regular file.",
        json!({}),
        &[],
    );
    add(
        "size",
        "File size",
        "Validation",
        "Check inclusive byte limits.",
        json!({"min":number(0),"max":number(1048576)}),
        &[],
    );
    add(
        "extension",
        "Extension",
        "Validation",
        "Match a filename extension, ignoring ASCII case.",
        json!({"extension":string("csv")}),
        &["extension"],
    );
    add(
        "mime",
        "MIME type",
        "Validation",
        "Match the media type inferred from the filename.",
        json!({"mime":string("text/csv")}),
        &["mime"],
    );
    add(
        "pattern",
        "Filename pattern",
        "Validation",
        "Match a filename glob.",
        json!({"pattern":string("*.csv")}),
        &["pattern"],
    );
    add(
        "checksum",
        "Checksum",
        "Validation",
        "Verify the BLAKE3 digest.",
        json!({"hash":{"type":"string","pattern":"^[a-fA-F0-9]{64}$"}}),
        &["hash"],
    );
    add(
        "metadata",
        "File metadata",
        "Data",
        "Record size, type and digest. Preserve the file.",
        json!({}),
        &[],
    );
    add(
        "delay",
        "Delay",
        "Logic",
        "Wait for a specified number of seconds.",
        json!({"seconds":number(1)}),
        &["seconds"],
    );
    add(
        "set",
        "Set variable",
        "Logic",
        "Set a branch-local variable using a template.",
        json!({"key":string("label"),"value":string("{stem}")}),
        &["key", "value"],
    );
    add(
        "condition",
        "Condition",
        "Logic",
        "Route matching values to success and mismatches to failure.",
        json!({"value":string("{ext}"),"equals":string("csv")}),
        &["value", "equals"],
    );
    add(
        "split",
        "Split",
        "Logic",
        "Forward the same immutable input to all success branches.",
        json!({}),
        &[],
    );
    add(
        "merge",
        "Merge",
        "Logic",
        "Concatenate active inputs in ascending source node ID order.",
        json!({}),
        &[],
    );
    add(
        "json",
        "Format JSON",
        "Data",
        "Parse JSON and write indented JSON.",
        json!({}),
        &[],
    );
    add(
        "json_schema",
        "Validate JSON",
        "Validation",
        "Check JSON against an inline JSON Schema without references.",
        json!({"schema":{"type":"string","maxLength":4096,"default":"{\"type\":\"object\"}"}}),
        &["schema"],
    );
    add(
        "csv",
        "Validate CSV",
        "Validation",
        "Parse comma-separated UTF-8 data with unique headers.",
        json!({}),
        &[],
    );
    add(
        "csv_to_json",
        "CSV to JSON",
        "Data",
        "Convert a CSV with headers to an array of objects.",
        json!({}),
        &[],
    );
    add(
        "json_to_csv",
        "JSON to CSV",
        "Data",
        "Convert a nonempty array of uniform flat objects to CSV.",
        json!({}),
        &[],
    );
    add(
        "xml",
        "Parse XML",
        "Validation",
        "Check XML element structure, rejecting DTDs.",
        json!({}),
        &[],
    );
    let dimension = json!({"type":"integer","minimum":1,"maximum":4096,"default":256});
    add(
        "thumbnail",
        "Thumbnail",
        "Images",
        "Fit within 256 × 256 pixels and encode PNG.",
        json!({}),
        &[],
    );
    add(
        "resize",
        "Resize",
        "Images",
        "Fit within the given pixel bounds and encode PNG.",
        json!({"width":dimension,"height":dimension}),
        &["width", "height"],
    );
    add(
        "convert",
        "Convert image",
        "Images",
        "Decode and re-encode in a different format.",
        json!({"format":{"type":"string","enum":["png","jpeg","webp"],"default":"png"}}),
        &["format"],
    );
    add(
        "image_metadata",
        "Image dimensions",
        "Images",
        "Read the width and height in pixels.",
        json!({}),
        &[],
    );
    for processor in super::native::registered() {
        let manifest = processor.manifest();
        assert!(
            identifier(manifest.id) && !manifest.id.contains('.'),
            "invalid native processor id"
        );
        assert!(
            !entries.iter().any(|e| e["id"] == manifest.id),
            "duplicate processor id"
        );
        entries.push(manifest.document());
    }
    super::commands::append(&mut entries);
    super::remotes::append(&mut entries);
    crate::endpoints::append(&mut entries);
    Value::Array(entries)
}

static REGISTRY: LazyLock<Value> = LazyLock::new(catalogue);
static SCHEMAS: LazyLock<BTreeMap<String, jsonschema::Validator>> = LazyLock::new(|| {
    REGISTRY
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["id"].as_str().unwrap().into(),
                jsonschema::validator_for(&m["schema"]).expect("invalid built-in schema"),
            )
        })
        .collect()
});
pub fn manifests() -> Value {
    REGISTRY.clone()
}

pub(super) fn schema(s: &str) -> Result<jsonschema::Validator> {
    fn restricted(v: &Value, depth: usize) -> bool {
        if depth > 20 {
            return false;
        }
        match v {
            Value::Object(m) => m.iter().all(|(k, v)| {
                !k.starts_with('$')
                    && !matches!(k.as_str(), "pattern" | "patternProperties" | "uniqueItems")
                    && restricted(v, depth + 1)
            }),
            Value::Array(a) => a.iter().all(|v| restricted(v, depth + 1)),
            _ => true,
        }
    }
    let schema: Value = serde_json::from_str(s)?;
    ensure!(restricted(&schema, 0), "unsupported schema feature");
    jsonschema::validator_for(&schema).map_err(|_| anyhow::anyhow!("invalid JSON Schema"))
}
pub(super) fn validate(n: &Node) -> Result<()> {
    let validator = SCHEMAS.get(&n.kind).context("unknown processor")?;
    let c = &n.config;
    ensure!(
        c.as_object()
            .is_some_and(|o| o.values().all(|v| !v.is_number() || v.is_u64())),
        "integer value outside supported range"
    );
    ensure!(validator.is_valid(c), "invalid processor parameters");
    match n.kind.as_str() {
        "pattern" => {
            glob::Pattern::new(c["pattern"].as_str().unwrap())?;
        }
        "size" => ensure!(
            c["min"].as_u64().unwrap_or_default() <= c["max"].as_u64().unwrap_or(u64::MAX),
            "min exceeds max"
        ),
        "delay" => ensure!(
            c["seconds"].as_u64().is_some_and(|s| s <= 86400),
            "invalid delay"
        ),
        "deliver" => {
            let folder = c["folder"].as_str().unwrap();
            ensure!(
                folder.split('/').all(|segment| safe_name(segment).is_ok()),
                "invalid destination folder"
            );
            if let Some(name) = c["filename"].as_str() {
                safe_name(name)?
            }
        }
        "rename" => safe_name(c["filename"].as_str().unwrap())?,
        "set" => ensure!(
            identifier(c["key"].as_str().unwrap()),
            "invalid variable name"
        ),
        "json_schema" => {
            schema(c["schema"].as_str().unwrap())?;
        }
        _ => {}
    }
    Ok(())
}
