# Security policy

Treat this version as pre-release. Report vulnerabilities privately to the repository maintainers using private vulnerability reporting if enabled. Include the affected revision and a minimal synthetic example. Never attach credentials, actual documents or production backups.

## Trust boundaries

- Bind to loopback and perform setup on a trusted host. The first caller able to complete setup becomes administrator. The Host check reduces browser rebinding risk but cannot authenticate network clients. Never expose a fresh installation. Require TLS, rate limits and private access at a reverse proxy.
- Passwords are hashed with Argon2id. Random session tokens are hashed in SQLite and expire after eight hours. Browser authorization uses explicit bearer headers and no ambient cookies. Do not log request headers, tokens or bodies. Two simultaneous authentication operations are allowed. Add per-client throttling upstream.
- Administrators may read all inputs, change workflows and route files to any enabled destination. Viewers can see job details including captured process output. Restrict command capture to trusted, non-confidential output. Audit records include attempted actions and are mutable by the storage administrator.
- Maintain two private administrator accounts if password rotation or recovery is needed. Changes to another account revoke its sessions and prevent stale logins from issuing fresh tokens. In-flight requests can finish. Webhook credentials are independent and require separate revocation.
- Isolate the service account. Keep the data root, its parents and backup paths private. Never allow producers to change root directories or files in the managed store. Capabilities and name checks reduce traversal risk. A hostile local account racing directory replacement is outside the supported deployment model.
- Treat files as hostile. Use OS CPU, disk, memory and process limits. Archive and image bounds do not guarantee decoder safety. External commands are trusted and unsandboxed. Use fixed command profiles, no shell and minimal environment. Do not enable tools on untrusted feeds without separate isolation.
- Protect master keys separately from snapshots. Never reuse an endpoint alias for an unrelated service. Restrict DNS and outbound access. Protect rclone configuration and service environment. SFTP requires pinned host keys. Never include secrets in node settings, variables, filenames or URLs.
- Treat statically linked processors as trusted service code. The SDK supplies bounded streams and metadata but does not prevent independent OS access. Only build reviewed extensions.
- Check stored artifacts and delivery receipts before retrying uncertain work. Stop Relay before restoring. Trust only authenticated backup sources. A manifest checksum cannot prove origin.

See docs/verification.md for tested boundaries and remaining gaps. No supported production release has been declared.
