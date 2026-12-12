# Changelog

## Unreleased · 0.1.0

- Bound encrypted HTTPS success receipts to the idempotency key, endpoint and payload. Older plaintext receipts block automatic replay and require review.

- Introduced the relay-sdk v1 Rust source contract and an independent extension with a streaming line counter and LF/CRLF normalization.

- Automatic restart and transient retries resume verified node checkpoints. Interrupted commands and remote uploads without a committed outcome require operator review.
- Prevented partial joins after an unhandled predecessor failure.

- Added persistent derived files with input lineage, per-attempt downloads, quota accounting, verified backup and guarded expiry.

- Added the standalone server, SQLite scheduler, streaming artifact store and versioned workflow execution.
- Added browser administration, visual graph editing, REST operations, webhook intake and offline CLI.
- Added account suspension, role changes and password reset with transactional session revocation.
- Added local and optional remote file automation, registered command profiles, verified snapshots and retention previews.
- Added synthetic lifecycle, processor, migration and browser tests and deployment configuration.
