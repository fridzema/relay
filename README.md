# Relay

**Watch. Process. Deliver.**

Relay is a self-hosted file automation service. Drop a file in a watched directory, upload it in the browser or post it to a workflow. Relay stores the original, pins the published graph, runs the processors and records each attempt. A single Rust binary serves the web application and runs the queue. SQLite and the local filesystem hold the state.

This is a pre-release build. Read [verification](docs/verification.md) and [security](SECURITY.md) before deploying.

![Workflow editor with an extension check connected to local delivery](docs/designer.png)

## Start locally

From the repository root with Docker Compose and BuildKit installed, run

```sh
docker compose up -d --build
docker compose ps
```

Open [localhost:8787](http://127.0.0.1:8787) privately and create the first administrator. There is no shared password. Complete setup before connecting a proxy. The named volume stores the data under /data in the container.

For a local Linux evaluation archive, see [packaging and checksum verification](docs/deployment.md#local-native-archive).

For a native build on Linux or macOS, install stable Rust, a C compiler, Bun and Node 24. Build the client before compiling the server.

```sh
(cd web && bun install --frozen-lockfile && bun run build)
cargo build --locked --release
export PATH="$PWD/target/release:$PATH"
umask 077
relay serve
```

### First workflow

1. Choose **New workflow**. Enter a name and set the inbox subfolder to `incoming`.
2. Add **Extension** and **Local delivery**. Use `csv` and `done` respectively. Drag a connection from the first node's success handle to the second node.
3. Publish. Upload a CSV through Workflows or place one in `relay-data/inbox/incoming` on a native install. Wait for the scan and stability interval.
4. Open Jobs to inspect the attempt. Compare the delivered file under `relay-data/outbox/done` with the original. An unsupported extension goes to Quarantine.

![Overview after the browser automation processed a file](docs/overview-1440.png)

[Tablet](docs/overview-820.png) · [Mobile](docs/overview-390.png) · [Backup management](docs/backups.png)
![Status graph and timeline for a processed file](docs/run.png)

### Workflows as code

The CLI uses exclusive offline access. Stop the service before operating on its data directory. Validate and import the example, then start the server to process queued work. Substitute the id printed by import.

```sh
relay workflow validate examples/csv.yaml
relay workflow import examples/csv.yaml
relay workflow list
relay workflow export "$ID" > exported.json
relay workflow run "$ID" batch.csv
relay serve
```

While serving, use the [API](docs/api.md) with an authenticated admin session.

```sh
curl -fsS -H "Authorization: Bearer $TOKEN" \
  -H 'Idempotency-Key: order-import-1' --data-binary @batch.csv \
  "http://127.0.0.1:8787/api/v1/workflows/$ID/run?name=batch.csv"
```

## Capabilities

- Visual editing, immutable publication, schema 1 YAML/JSON, conditional branches, parallel steps and deterministic joins. Try [conditional routing](examples/route.yaml) or [fan-out and archival](examples/distribute.json).
- Streaming input, BLAKE3 verification, polling and filesystem notifications, readiness markers, managed inputs and derived files with parent links, bounded queues, lease recovery, retry and quarantine.
- [Rust processor SDK](docs/plugin-development.md), streaming [line normalization and counting](examples/normalize.yaml), file checks, templates, metadata, ZIP, CSV, JSON, XML, images and verified local delivery. Operator-configured tools can add PDF processing. Optional HTTPS, SFTP and S3-compatible connections require provisioning. Read [processor contracts](docs/plugin-development.md) and [remote source requirements](docs/remote-sources.md).
- Administrator and viewer roles, encrypted HTTPS credentials, revocable upload webhooks, audit records, metrics and verified snapshots from the UI or offline CLI.

## Operating boundaries

Use trusted operators and a dedicated private service account. Keep SQLite on a local disk. Stability checks are heuristics. Adopt atomic handoff, explicit markers and unique immutable source names. Automatic recovery resumes verified checkpoints. Manual retry replays the entire graph. External effects can be uncertain. Registered commands have the service account's OS permissions. Operator retries can retain additional derived files until offline pruning. Online snapshots require a quiet queue. CLI backups and retention require downtime. The UI shows up to 500 workflows. Per-node execution history lives in job details.

[Architecture](docs/architecture.md) · [Storage](docs/storage.md) · [Deployment and restore](docs/deployment.md) · [Troubleshooting](docs/troubleshooting.md)

## Development

Run `scripts/check` with the prerequisites in [development](docs/development.md). See [contributing](CONTRIBUTING.md), [roadmap](PLAN.md) and [current status](PROGRESS.md). Remaining work includes stronger integration tests against real remote services, more complete administration and accessibility coverage, and a release dependency and license review.

Apache License 2.0. See [LICENSE](LICENSE) and [third-party notices](THIRD-PARTY-NOTICES.txt).
