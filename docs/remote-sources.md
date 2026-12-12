# Remote hotfolders

An operator can map an SFTP directory or S3-compatible prefix to an inbox folder. Relay invokes `/usr/bin/rclone` without a shell. Only the operator can select the remote profile and path. Install rclone and use read-only credentials scoped to the source directory or bucket prefix. Restrict filesystem permissions on the profile, key material and data directory. Verify host keys for SFTP and require TLS for S3.

For example, point `RELAY_REMOTES` at an absolute path to this JSON file.

```json
{
  "PARTNER": {"kind":"sftp","prefix":"incoming","pickup":"partner"},
  "ARCHIVE": {"kind":"s3","prefix":"acme-bucket/orders","pickup":"orders"}
}
```

Set `RELAY_PARTNER_HOST`, `RELAY_PARTNER_USER`, `RELAY_PARTNER_KEY_FILE` and `RELAY_PARTNER_KNOWN_HOSTS_FILE` in the service environment. Both files need absolute paths. For S3, provide `RELAY_ARCHIVE_PROVIDER`, `RELAY_ARCHIVE_ACCESS_KEY_ID` and `RELAY_ARCHIVE_SECRET_ACCESS_KEY`, plus region and HTTPS endpoint where required by the provider. Keep these out of workflows, version control and logs. Restart to reload. Check the service log for rejected profile settings before publishing.

Publish a workflow with `source: partner` or `source: orders`. Reserve that folder exclusively for the remote. Use a fresh folder if changing the remote or prefix. Relay checks enabled published workflows at startup and polls again 60 seconds after completing each pass. Multiple remote folders share one sequential scanner. Transfers already started may finish after pause. Hotfolder filters apply locally after landing, so expose only material intended for Relay.

## Producer contract

- Publish immutable files with unique basenames using ASCII letters, numbers, underscores, dots and hyphens, at most 240 bytes. Use a temporary suffix and rename on SFTP. On S3, finish each upload under a new key.
- Pickup covers the top level only. Hidden names and files ending in `.tmp`, `.part` or `.crdownload` are ignored. Objects must be at least ten seconds old according to rclone. Age alone cannot guarantee completion. For stronger handoff, set `watch.ready_marker: true` and publish a sibling `.ready` file after the data.
- Keep listings below 10,000 files and 4 MiB of JSON. Listing timeout is 90 seconds and transfer timeout is 30 minutes per file. Each file must fit RELAY_QUOTA_BYTES and leave 64 MiB free before download. Provision additional capacity for the inbox, which is outside the managed-artifact quota. Rotate source files after confirming ingestion.

## Recovery

Pickup never removes or writes remote files. Each download streams into a hidden file, checks byte count, syncs and verifies its BLAKE3 digest by rereading. Publication requires a filesystem supporting hard links and directory synchronization. An existing collision must match the new digest exactly. A SQLite inventory records published names and checksums. The scanner verifies the checksum on ingestion. A missing local copy may be downloaded again. The remote event key uses workflow, folder, relative path and digest, so rehydration does not enqueue a duplicate.

A changed size or modification time for an inventoried name flags an error. Replacing remote data while preserving both attributes can go undetected. The local digest checks storage and transfer handling. It cannot authenticate the original producer. Diagnose errors by checking credentials, availability, free space and immutable naming. Clean abandoned hidden staging files only while Relay is stopped. Preserve the external profile and authentication material separately from the snapshot.

Run `cargo test --lib store::remote` to check basename restrictions and exercise a temporary local rclone backend where installed. See development.md for loopback SFTP and S3-compatible TLS tests. External provider behavior requires separate verification.
