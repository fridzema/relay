# Relay standalone roadmap

The release target is a single-tenant, single-server Apache-2.0 application. Run synthetic integration checks throughout. A milestone closes only after the remaining items in its row have corresponding evidence in docs/verification.md.

|Phase|Requires|Acceptance criteria|Remaining work|
|---|---|---|---|
|1. Foundation|Local Rust and Bun toolchains|Reproducible locked builds, validated environment, additive migrations, process lock, local artifact directory, logging and CLI|Broader invalid configuration and upgrade matrix|
|2. Reliable execution|1|Version-pinned DAG execution, concurrent claims, joins and failure paths, lease fencing, deterministic retry budget, cancellation, SIGKILL recovery, quarantine, explicit cleanup|Restart from verified checkpoints, richer effect reconciliation and fault injection under storage failures|
|3. File automation|1–2|Reconciled polling, readiness markers, duplicates, uploads and hooks, optional SFTP/S3, verified local and HTTPS delivery, allowlisted commands, documented schema and examples|Broader processor set, portable extension SDK, provider and mounted-share matrix, connection tests|
|4. Platform|1–3|Administrator setup, least-privilege reads and restricted ingress tokens, revocation, audit records, streaming, documented API and metrics|Self-service password rotation, broader controls and complete response schemas, request throttling and event coverage|
|5. Web|3–4|Visual publication, version history, graph status, manual execution, administration, mobile/tablet/desktop tests, dark and light themes|Full keyboard editing, forms and component coverage, large-list navigation, frontend dependency migration|
|6. Operations|2–5|Verified backup, isolated restore, safe maintenance and pruning, health, non-root container, persistent configuration|macOS, reverse proxy, upgrades and sustained container restart checks|
|7. Hardening|1–6|Adversarial and property testing, dependency and licensing checks, measured 100k history and multi-GiB performance, audit sensitive code|Full disk and network interruption tests, independent security review, target-specific notices review and accessibility review|
|8. Candidate|1–7|Run all 27 original scenarios, mandatory gates and image smoke test on fresh data. Reconcile documentation and triage defects by severity. No unresolved release blockers.|Do not tag v1 until all release criteria are evidenced|

Distributed workers, multi-tenant infrastructure, billing, SSO, marketplaces and arbitrary scripting remain outside the scope.
