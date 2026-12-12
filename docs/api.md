# REST API

Base path `/api/v1`. Retrieve `GET /openapi.json` for operations and request shapes. Health, readiness, setup state and login are public. Send JSON with Content-Type application/json, maximum 1 MiB. Responses normally contain JSON. Errors normally have an error string. Tokens expire after eight hours. Setup requires a loopback Host header and an empty user table. Use localhost for setup before attaching a proxy.

|Operation|Usage|
|---|---|
|POST setup or login|username and password (12–256 bytes). Returns token and role. Use Authorization Bearer. POST logout revokes.|
|GET users, POST users|Admin lists or adds users with role viewer or admin.|
|POST users/access|Admin sends username, revision from GET users, role, enabled (boolean) and optional new password for another account. The update invalidates existing sessions atomically. Stale revisions and self-edits return 400. GET users returns enabled as 0 or 1.|
|GET workflows, POST workflows|List definitions or create a draft from a schema 1 object. PUT workflows/{id} replaces draft.|
|POST workflows/validate|Validate without saving.|
|POST workflows/{id}/publish or pause|Append immutable version or toggle scheduling. GET workflows/{id}/versions reads published definitions.|
|POST workflows/{id}/run?name=batch.csv|Raw binary body. Optional Idempotency-Key scoped to workflow and matched against name and BLAKE3. Returns job id.|
|GET jobs or jobs/{id}|Filter list with status. Detail includes step attempts, job events and outputs. Each output row identifies one parent, the producing step, attempt, file ID, name, size, BLAKE3 checksum and expiry flag. Joins can return several rows for one file. POST jobs/{id}/cancel or retry. A manual retry replays the entire graph and can repeat earlier deliveries. Automatic recovery resumes verified checkpoints.|
|GET artifacts or artifacts/{id}|Metadata list or binary download.|
|GET credentials, POST credentials|List endpoint labels and provisioning flags. Set encrypted token with name and secret.|
|GET processors, sources, audit|Manifests, last source observations and administrative request history.|
|GET stats, metrics, events|JSON totals, Prometheus text or two-second SSE snapshots. Reconnect after ten minutes.|
|GET health, ready|Database connectivity probe.|

Collection pagination uses limit (default 100, max 500) and offset in reverse insertion order for users, workflows, jobs, artifacts, sources and audit. Timestamps use Unix seconds. Viewer access covers jobs including details, sources, processors and metrics. Mutations except logout require administrator access.

```sh
api=http://127.0.0.1:8787/api/v1
curl -fsS -H "Authorization: Bearer $TOKEN" "$api/jobs"
curl -fsS -H "Authorization: Bearer $TOKEN" -H "Idempotency-Key: batch-42" \
  --data-binary @batch.csv "$api/workflows/$ID/run?name=batch.csv"
```

Use a private shell and protect process arguments. Never put tokens in URLs or workflows.

## Scoped webhook intake

With administrator authorization, POST `workflows/{id}/hooks` after publication. The response includes a random id, a one-time token and a Unix expiry 90 days ahead. Transfer the token directly into the producer's secret store. GET `hooks` lists metadata only. DELETE `hooks/{id}` revokes the token. Restore invalidates hooks and sessions.

POST `hooks/{id}?name=input.csv` with that hook's bearer token and the raw file. It can submit only to its own workflow's currently published version. The optional Idempotency-Key namespace is private to the hook. A revoked hook cannot authorize new requests. Already accepted jobs remain scheduled.

## Concurrency and maintenance

Draft creation and update return a revision digest. Pass it as the optional `revision` query parameter to publication. The server compares it with the saved definition under the publication transaction. This prevents publishing a different draft if another writer saves between the two requests. Draft edits themselves remain last-writer-wins.

GET `backups` lists online snapshot ids and creation times. POST `backups` creates a verified snapshot and returns its id. POST `backups/{id}/restore` stages a verified copy under recoveries and returns the new directory id. These operations are restricted to administrators. Neither accepts a filesystem path. They can take longer than a proxy timeout. Check the directory and inventory before retrying.
