# Deployment and recovery

Build on Linux with stable Rust, gcc, pkg-config, Bun and Node 24. On macOS install Xcode command line tools, rustup, Bun and Node 24. Build as in the README. macOS filesystem behavior is unverified. Run as a dedicated non-root user with umask 077. Keep RELAY_DATA on a private local volume. Use a supervisor that sends SIGTERM and allows outstanding requests to drain. Rotate stderr logs externally. Configuration is read from the process environment, see .env.example. No dotenv loader runs.

Docker Compose binds only host loopback. The non-root service needs UID 10001 write access to /data. Map only specific feed and delivery directories for outside producers. The default named volume persists through recreation. Never remove the volume to reset a password. For environments with a TLS inspection proxy use the public trust bundle as a BuildKit secret during build.

```sh
docker build --secret id=ca,src=/etc/ssl/certs/ca-certificates.crt -t relay-relay .
docker compose -p relay up -d --no-build
```

Complete setup on a trusted local machine before allowing network access. For a remote server use an SSH local port forward to 127.0.0.1:8787. Keep this release on a private network. An example Caddy configuration follows. Apply upstream authentication, rate and body limits appropriate to the deployment.

```
relay.example.org {
    reverse_proxy 127.0.0.1:8787
}
```

## Optional HTTPS destination

Set RELAY_ENDPOINTS to an operator-owned JSON file such as `{"archive":"https://files.example.org/incoming"}`. Only approve trusted fixed HTTPS URLs. URLs cannot contain credentials, query strings or fragments. Protect DNS and enforce egress limits outside Relay. Generate a separate key once with `(umask 077 && openssl rand 32 > relay.key)` in a new private directory. Set RELAY_KEY_FILE to its absolute path. Keep a separate protected backup of the key. For a private CA, set RELAY_CA_FILE to a PEM trust anchor used by HTTPS and rclone. Restart, provision the bearer token in Credentials and select HTTPS delivery. XChaCha20-Poly1305 binds the token to its URL. Keep aliases and tool profiles stable across retries.

The processor posts raw bytes without redirects or proxy inheritance. It sends an Idempotency-Key equal to BLAKE3 of job UUID, colon, node ID. An empty receipts/key file means uncertain delivery. Relay makes a streaming BLAKE3 pass over the managed file before sending it. A 2xx response creates an authenticated encrypted receipt bound to the idempotency key, endpoint URL and file digest. Only a matching receipt suppresses replay. Changing an endpoint, changing payload bytes, damaging the record or attempting to replay an older plaintext receipt blocks delivery pending investigation. Changing a bearer token does not change the receipt identity. Keep the master key available when restoring. Before upgrading an installation with plaintext receipts, reconcile outstanding requests with the receiver. Preserve the originals as evidence. After a timeout, stop the service and reconcile the key with the receiver. Only after confirmed non-delivery move the empty record to private evidence storage and retry. A confirmed external success with a lost response needs operator reconciliation. Never promise exactly-once behavior.

## Backups and upgrades

Stop the service and prevent other operators from changing files. Run these commands with the same environment and service account. Use new paths outside the live tree.

```sh
relay --data live backup create snapshot
relay --data recovered backup restore snapshot
relay --data recovered doctor
relay --data recovered jobs list
```

Snapshot contents include the SQLite database, published definitions, users, job history, registered inputs and derived artifacts, encrypted credentials and HTTPS receipts. Restore verifies BLAKE3 and database integrity and invalidates sessions and webhook tokens. Checksums do not authenticate a backup. Protect snapshots like the live store. Keep keys, tool and endpoint profiles, environment, inbox originals and delivered files separately. Scratch and staging are excluded. Test restore with network isolated and inspect unfinished jobs before starting workers. For upgrades snapshot first, test a restored copy with the new binary and switch the data path after verification. Roll back with the previous binary and its matching snapshot. Never downgrade a migrated database in place.

## Online administration

Use **Backups** after jobs and uploads drain. The maintenance lock excludes upload acceptance, new job claims and credential changes. Snapshot creation uses SQLite VACUUM INTO to capture a consistent database image while administrative writes can continue. Managed artifacts and receipts remain stable under the lock. Remote landings and user-managed output directories are outside the snapshot. Incoming requests may need to retry. Pause noisy feeds first.

Relay stores online snapshots in `RELAY_DATA/backups/<id>`. Move a verified copy to protected independent storage. A same-volume snapshot cannot protect against device failure. **Restore copy** verifies checksums, database integrity, references and the managed file inventory. It creates `RELAY_DATA/recoveries/<new-id>` and does not change the live installation. Stop the service and move the recovered directory to a new dedicated data root before activating it. Reissue webhook credentials. Budget space for database, retained bytes, credentials and receipts. The initial free-space check is an estimate. Snapshot manifests have a 128 MiB limit.

## Local native archive

Run `scripts/package` on the intended platform. It builds the frontend and server, then writes a tarball and SHA-256 file under `target/packages`. Verify with `sha256sum -c relay-0.1.0-Linux-x86_64.tar.gz.sha256` in that directory. Extract into a fresh private directory and run `umask 077` followed by `./relay serve` inside the extracted folder. Set RELAY_DATA to a separate durable directory before upgrades. The checksum detects accidental damage. These local evaluation archives are unsigned and require compatible host system libraries. Optional connectors and external PDF tools require separate installation.
