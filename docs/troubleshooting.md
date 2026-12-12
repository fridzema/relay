# Troubleshooting

|Symptom|Action|
|---|---|
|Setup fails|Use localhost through a private connection. Check whether another operator already initialized this data directory.|
|Blank UI or 404|Run the web production build before rebuilding Relay. Check the proxy passes /api/v1 requests unchanged.|
|Unable to open database|Stop the other owner. Keep the database local and writable. Run relay doctor as the service account. Never delete WAL files manually.|
|Source unhealthy|Check service account permissions, source health, glob, file suffix, size, marker and recent changes. Remote pickup can report unhealthy until its first successful inventory. Check the configured profile and host verification.|
|No new job after reusing a name|Check deduplication in storage.md. A stable name with the same modification time and size is the same local source event.|
|Job quarantined|Inspect the job timeline and failure route. Check the pinned version and checksum. Publishing a corrected version does not change this job. Submit a new input for the new version.|
|Recovery required|Confirm external effects and destination hashes. After correcting the failure, use Retry in Jobs or the offline CLI.|
|Input rejected for capacity|Stop sending data. Check free space, registered quota, pending jobs and scratch use. Make a backup, preview retention, then expire only approved artifacts.|
|Destination collision|Compare BLAKE3, choose a unique template or ask the destination owner to reconcile. Never enable overwrite just to bypass a collision.|
|HTTPS outcome uncertain|Check the receiver by Idempotency-Key. Empty, damaged, legacy and mismatched receipts block replay. Never assume a blocked request failed to arrive. Follow deployment.md.|
|Tool missing|Check absolute program paths, environment references, access bits and optional dependencies. Restart after changing profiles.|
|Backup restore rejected|Check the manifest, original files, permissions and target. Restore only into a new directory. Do not edit checksums to force acceptance.|
