# Architecture

Relay runs one Tokio process per local data directory. Axum serves the embedded Vue build and REST surface. The CLI and API share platform operations. A process lock serializes service ownership and offline maintenance. SQLite stores versioned definitions, operational state and authentication. The filesystem holds file bytes, encrypted connector secrets and HTTPS receipts.

```mermaid
flowchart LR
  UI[Vue Flow] --> API[Axum]
  API --> P[Platform]
  CLI --> P
  P --> DB[(SQLite WAL)]
  API --> I[Ingestion]
  Scan[Notify and polling] --> I
  I --> A[(Managed files)]
  I --> DB
  DB --> W[Leased workers]
  W --> E[Workflow executor]
  A --> E
  E --> D[Local, HTTPS, SFTP or S3 delivery]
  E --> |checkpoints| W
  W --> DB
```

See [storage](storage.md) for transaction boundaries, [processor contracts](plugin-development.md) for branch behavior and [decisions](adr/001-standalone.md). The [checkpoint decision](adr/003-checkpoints.md) describes resumable node state and replay boundaries. The [native SDK](plugin-development.md) separates stream processors from the trusted host adapter. There is no distributed coordination. A worker needing an external side effect must either reconcile by identity or surface uncertainty for human review.
