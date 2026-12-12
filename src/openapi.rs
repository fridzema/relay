use serde_json::{Value, json};
// The same workflow schema applies to API and on-disk definitions.
pub fn document() -> Value {
    let mut spec = json!({"openapi":"3.1.0","info":{"title":"Relay","version":env!("CARGO_PKG_VERSION")},"servers":[{"url":"/api/v1"}],"security":[{"session":[]}],"components":{"securitySchemes":{"session":{"type":"http","scheme":"bearer"}}},"paths":{}});
    for route in [
        "backups",
        "hooks",
        "health",
        "ready",
        "setup",
        "stats",
        "jobs",
        "jobs/{id}",
        "workflows",
        "workflows/{id}/versions",
        "sources",
        "artifacts",
        "artifacts/{id}",
        "users",
        "processors",
        "credentials",
        "audit",
        "metrics",
        "events",
        "openapi.json",
    ] {
        operation(&mut spec, "get", route, None);
    }
    for route in [
        "setup",
        "login",
        "logout",
        "backups",
        "backups/{id}/restore",
        "users",
        "users/access",
        "credentials",
        "jobs/{id}/cancel",
        "jobs/{id}/retry",
        "workflows",
        "workflows/validate",
        "workflows/{id}/publish",
        "workflows/{id}/hooks",
        "hooks/{id}",
        "workflows/{id}/pause",
        "workflows/{id}/run",
    ] {
        let body = match route {
            "login" | "setup" | "users" => Some(
                json!({"type":"object","required":["username","password"],"properties":{"username":{"type":"string"},"password":{"type":"string","format":"password","minLength":12},"role":{"enum":["admin","viewer"]}}}),
            ),
            "users/access" => Some(
                json!({"type":"object","required":["username","role","enabled","revision"],"properties":{"username":{"type":"string"},"password":{"type":"string","format":"password","minLength":12},"role":{"enum":["admin","viewer"]},"enabled":{"type":"boolean"},"revision":{"type":"integer"}}}),
            ),
            "credentials" => Some(
                json!({"type":"object","required":["name","secret"],"properties":{"name":{"type":"string"},"secret":{"type":"string","format":"password"}}}),
            ),
            "workflows" | "workflows/validate" => Some(schema()),
            _ => None,
        };
        operation(&mut spec, "post", route, body);
    }
    operation(&mut spec, "delete", "hooks/{id}", None);
    operation(&mut spec, "put", "workflows/{id}", Some(schema()));
    spec
}
fn schema() -> Value {
    let mut s: Value = serde_json::from_str(include_str!("../docs/workflow.schema.json"))
        .expect("workflow schema");
    s["$id"] = json!("https://relay.invalid/workflow-v1");
    s
}
fn operation(doc: &mut Value, method: &str, path: &str, body: Option<Value>) {
    let mut op = json!({"responses":{"200":{"description":"Success"},"default":{"description":"Request failed","content":{"application/json":{"schema":{"type":"object","properties":{"error":{"type":"string"}}}}}}},"parameters":[]});
    if matches!(
        path,
        "login" | "setup" | "health" | "ready" | "openapi.json"
    ) {
        op["security"] = json!([])
    }
    if path.contains("{id}") {
        op["parameters"] =
            json!([{"name":"id","in":"path","required":true,"schema":{"type":"string"}}])
    }
    if let Some(schema) = body {
        op["requestBody"] =
            json!({"required":true,"content":{"application/json":{"schema":schema}}})
    }
    if path.ends_with("/run") || (path == "hooks/{id}" && method == "post") {
        op["parameters"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"name","in":"query","required":true,"schema":{"type":"string"}}));
        op["parameters"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"Idempotency-Key","in":"header","schema":{"type":"string"}}));
        op["requestBody"] = json!({"required":true,"content":{"application/octet-stream":{}}});
    }
    doc["paths"][format!("/{path}")][method] = op;
}
#[test]
fn upload_contract() {
    assert_eq!(
        document()["paths"]["/workflows/{id}/run"]["post"]["parameters"][2]["name"],
        "Idempotency-Key"
    )
}
