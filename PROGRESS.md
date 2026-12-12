# Relay 0.1.0 · pre-release

As of 2026-12-12 UTC the repository contains a working embedded web app, Rust server, offline CLI, versioned SQLite migrations, local automation, optional operator-configured connectors, backup and recovery, CI, packaging and documentation. No release has been published. See [PLAN](PLAN.md) for phase dependencies and remaining acceptance criteria.

## Decisions and completed work

One process owns a private data directory. Immutable versions, a leased SQLite WAL queue and streaming BLAKE3 ingestion are shared by HTTP, frontend, CLI and scans. Capability-relative local delivery, registered integrations and encrypted HTTPS credentials limit operator configuration. Remote tests used local synthetic services. Recovery has at-least-once semantics. See [architecture](docs/architecture.md) and [storage](docs/storage.md).

## Evidence

- scripts/check passed with 37 Rust tests, four Vitest tests, the lifecycle harness, one Chromium end-to-end scenario, release builds, formatters, Clippy, ESLint, type checks, cargo audit and cargo deny. Duplicate dependency warnings remain. Bun audit found no vulnerabilities across 275 packages.
- scripts/package and scripts/package-smoke passed on Linux x86-64. The unsigned archive and SHA-256 sidecar are under target/packages.
- scripts/container with a BuildKit CA secret and scripts/compose-smoke passed. bash tests/s3.sh and bash tests/sftp.sh passed against local fixtures. scripts/benchmark verified 2 GiB at 204.4 MiB/s and measured 0.454 ms mean warm list reads with 100,000 jobs.
- [Verification](docs/verification.md) records detailed results and boundaries. Re-run scripts/check after changes.

## Active work and next acceptance test

Migrations 7 and 8 add account revocation and derived file lineage. Account changes invalidate sessions transactionally. Derived bytes and parent links now survive verified backup, restore and job inspection. Expiry covers completed jobs only.

Migrations 9 and 10 add fenced completion checkpoints and uncertain-dispatch review. Automatic retries reuse the pinned graph state after byte and ancestry verification. Manual retries start a new sequence. The independent Rust SDK and text processor example are integrated into the registry, worker and packaging. HTTPS success receipts now bind endpoint and payload. Follow [upgrade precautions](docs/deployment.md) for older receipts.

Next add a durable reconciliation operation for an administrator to resolve ambiguous external outcomes. First test an HTTPS receiver that accepts the bytes and drops the reply. Require verified evidence of receipt or non-delivery for the same key, endpoint and digest. Persist who made the decision and when. A confirmed delivery must never be resent on restart. A non-delivery confirmation must authorize at most one new dispatch before another review. Expose identical state through CLI, API and job details.

## Outstanding and known issues

Scratch, external destinations and environment profiles remain outside snapshots. Pre-upgrade steps lack restorable checkpoints. A lost external acknowledgement still needs manual reconciliation. Some external effects can repeat or survive cancellation. SDK compatibility testing, broader processor and connector controls, administrative settings, richer diagnostics, per-client throttling, full keyboard interaction and accessibility coverage remain open. Real share outages, provider deployments, device-full failures across all write boundaries, macOS, hosted CI and external security review remain unverified. Do not tag v1.
