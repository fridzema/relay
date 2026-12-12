# Verification report · Relay 0.1.0

Local verification on 2026-12-12 UTC. Repository started empty. All jobs, files, users, passwords, TLS certificates and SSH keys used in tests were synthetic. No external provider account was used. This evidence supports a pre-release build. It does not certify production suitability.

## Environment and gates

Debian 13.7 x86-64, Linux 6.18.64, AMD EPYC 9V74, five visible CPUs with a four-core quota, approximately 17 GiB visible memory and a 32 GiB overlay filesystem. Stable Rust/Cargo 1.100.1, Bun 1.4.5, Node 24.22.3, Chromium 156.0.8078.79, rclone 1.60.1-DEV. The client was built and embedded before launching the tests.

|Gate|Evidence|
|---|---|
|Rust formatting and Clippy|cargo fmt --all -- --check and locked workspace Clippy with all features, all targets and warnings denied|
|Rust tests|37 passed across the workspace, zero ignored. Includes all 4,096 loop-free directed graphs on four labeled nodes compared with an independent oracle. Fresh and upgraded SQLite, ownership, restart, source scanning, processors, encryption, backup, retention, validation and remote fixture tests|
|Production build|Locked workspace release compile. Native executable includes web assets.|
|Web|Frozen Bun install, Prettier, ESLint, strict vue-tsc, four passing Vitest tests and Vite production build|
|Browser|One Playwright scenario passed in Chromium in 9.9 s, including account suspension. Captured desktop designer, run and backups, plus overview at 1440, 820 and 390 CSS pixels. Axe WCAG A/AA tags checked on the mobile overview only.|
|Dependency review|Initial RustSec scan reported ten advisories and an unmaintained YAML backend. Upgraded SQLx, bundled SQLite, ZIP and XML and replaced the YAML implementation with serde-saphyr. Final cargo audit checked 367 locked dependencies against 1,641 advisories. Both cargo audit and cargo deny check passed. MIT-0 permission text reviewed for borrow-or-share. Duplicate dependency warnings remain. Bun audit found no vulnerabilities across 275 packages.|
|Linux archive|scripts/package and scripts/package-smoke passed. Verified SHA-256, extracted the native archive, validated the CSV workflow, queued the normalization example via CLI, compared delivered bytes, confirmed readiness and embedded HTML after startup, sent SIGTERM and ran the offline integrity check.|
|Image|scripts/container built a multi-stage image and fetched readiness and the embedded HTML from an isolated network. scripts/compose-smoke checked UID 10001 and a persisted marker across forced recreation, then removed the unique test resources. The host port mapping was suppressed for this test.|
|Provider integrations|bash tests/sftp.sh and bash tests/s3.sh passed on the release binary. The tests use an rclone SFTP server with generated host and user keys and S3rver 3.7.1 with a temporary TLS certificate. Both performed remote pickup, a fixed object download and a verified upload. No production service was contacted.|

The sandbox initially disallowed listener binding and registry access. Approved commands supplied loopback and package access. Docker required the public host CA bundle mounted as a BuildKit secret during dependency installation. A previous build exhausted the environment's VFS layer capacity. Reclaimed Relay-specific build cache entries and used read-only input mounts for the Rust build. No certificate bypasses were used.

Run scripts/check, bun audit in web, the two connector fixture scripts, scripts/benchmark, scripts/container and scripts/compose-smoke to reproduce the local checks. An earlier browser test timed out because the account access selector was looked up by exact label text. Using the accessible combo box role and name resolved the mismatch. The test verifies the disabled state in the table after saving.

## End-to-end evidence

|Requested scenarios|Procedure and observed result|
|---|---|
|1–6|web/tests/relay.spec.ts starts a fresh service, creates the administrator, signs out and in, configures a hotfolder, adds two processors, drags their connection and publishes.|
|7–13|Writes a CSV, waits for completion and checks exact destination bytes, stored size and both completed nodes on the job graph. Local publication also rereads the staged file and compares BLAKE3.|
|14–16|tests/lifecycle.mjs exercises streaming REST execution, CLI JSON export, reimport and CLI enqueue. Restarted server completes the enqueued file.|
|17–20|A delay exceeds its timeout. The job enters retry_scheduled and exhausts two attempts. Invalid extension quarantines. Blocking the output directory triggers a permanent failure. Removing the obstruction and retrying succeeds.|
|21–24|SIGKILL during a delay, restart, second attempt, matching delivery. A second kill after CSV conversion verified one conversion, stable artifact ID, restored line count and JSON delivery. Concurrent inputs include an invalid upload and a hotfolder file. Store tests compete for a claim and fence the stale owner. Duplicate uploads and folder rescans reuse the accepted identity.|
|25–27|Snapshot to a new directory, restore elsewhere and inspect prior completion and attempt number. Rust tests check tampered payloads, paths, links, missing entries and occupied targets. Playwright also creates a local backup and restores an inactive copy.|
|Additional controls|Viewer denial, revoked sessions and webhooks, idempotency mismatch, unsafe upload name, checksum corruption, malicious ZIP, symlink rejection, invalid graphs, quota exhaustion, orphaned staging, timed-out commands, and encrypted credential tampering. An HTTPS fixture broke the connection after receiving the body. A manual retry did not issue another request. A stale revision could not be published. Disabling users revoked their sessions. Account revision checks rejected stale updates and old passwords failed after reset. A CSV conversion survived backup and isolated restore with matching parent links and BLAKE3. Retention protected both input and output while active. A stale worker could not register an output. A simulated uncommitted file was preserved and excluded from the artifact index on restart.|

## Checkpoint and extension review

- A new SIGKILL test failed against the earlier release because the second attempt registered a duplicate CSV conversion. With schema 9 it reused the first artifact ID and restored the variable used in the destination filename. Another test consumed a delivered file and simulated a crash after the delivery checkpoint. Recovery preserved the handled failure path and did not publish the file again.
- Unit tests independently corrupt managed bytes, remove the output, erase parent links and change the pinned checkpoint version. All four cases quarantined before delivery. Automatic retries reused an output. Manual retry generated a new one. An unhandled branch failure blocked a dependent join while an independent sibling delivered.
- A simulated interrupted command initially returned to queued. With schema 10 both that test and the analogous remote upload require operator review.
- Rustdoc built the SDK and extension with warnings denied. A separate text processor crate passed boundary-split CRLF, cancellation and line counting tests. Host tests verified the writer ceiling, schema rejection, manifest discovery and a normalization-to-delivery pipeline.
- The authenticated receipt test rejected swapped keys, endpoints, payloads, empty and legacy receipts. The local HTTPS receiver saw only one request across two attempts after successful delivery followed by a downstream failure. The remaining limitation is reconciliation after an ambiguous send across arbitrary external systems.

## Release benchmarks

Run scripts/benchmark with default settings. These are single-host observations, not service-level targets. Linux wait4 counters include setup and cleanup. Measurements include the checkpoint and SDK changes. The first large-file run stopped below the benchmark’s 6 GiB free-space threshold. The rerun completed after removing only Relay intermediate Docker cache layers. A separate earlier run measured 126.5 MiB/s and 0.427 ms mean warm list reads. There is substantial run-to-run variation. Concurrent builds and filesystem cache state affect timing.

|Workload|Observed result|
|---|---|
|100,000 synthetic completed jobs sharing one empty input|1.386 s seed, 44,978,176-byte database after close. Stats 7.97 ms. Most recent 100 jobs averaged 0.454 ms over 50 warm reads. A new four-byte input through the existence check completed in 15.14 ms with 5 ms polling. Peak RSS 30,512 KiB. CPU 0.761 user and 0.646 system seconds.|
|2 GiB repeating-byte stream to a verified local destination|4.491 s to ingest. 10.018 s through completion, including worker verification and delivery readback, or 204.4 MiB/s. An independent final digest and length check passed. Peak RSS 25,644 KiB. CPU 3.384 user and 6.033 system seconds. Approximately 4 GiB retained for input plus delivery.|
|Release process sampled during the backup-enabled lifecycle run|112 ms from spawn to first healthy response with polling, 86–193 ms on four restarts. A 32 MiB loopback HTTP submission took 240 ms. Linux VmHWM at that sample was 31,268 KiB. This is not a long-duration idle measurement.|

## Review and disposition

- **Release blockers.** Complete effect reconciliation and a broader SDK compatibility matrix remain open. Restart resumes verified checkpoints. Manual retry replays the original graph. Non-idempotent tools can repeat effects. A committed delivery may survive a cancellation. Do not promise exactly-once behavior.
- **Security.** Operator trust is required for executable registration, input producers with filesystem access, remote profiles and private storage roots. The process is unsandboxed. Setup must occur privately. Public exposure needs independent review, per-client throttling, fuller access lifecycle controls and TLS enforcement. No penetration test was conducted.
- **Reliability.** Quota exhaustion and staging interruption were simulated. Full-device failure at every persistence boundary, real SMB/NFS disconnects, external provider outages, process descendants and prolonged high load remain unverified. Long-lived scratch and output capacity require monitoring. Step timeouts cannot forcibly stop arbitrary blocking Rust code.
- **Product and usability.** Form and component tests remain limited. There is no comprehensive manual accessibility audit. Workflow lists cap at 500. Source and destination management is primarily through workflows and operator profiles. Dedicated connection tests and full health/history controls, configuration editing, richer telemetry and log retention remain incomplete.
- **Distribution.** GitHub Actions, macOS, public reverse proxies and provider-specific deployments were not exercised. Vue Flow 1.x should be evaluated for migration. Third-party notices were collected for the Linux and web dependency trees. Release packaging needs a separate final license review for each target.

See PROGRESS.md for the next acceptance test. Do not tag this build as v1.
