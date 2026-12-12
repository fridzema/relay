# Storage and recovery

Use a private local data directory on durable storage. Give the service account exclusive control of the root, database, managed artifacts and scratch directories. Mount network shares only beneath inbox and outbox. The SQLite database uses WAL, foreign keys and FULL synchronization. Run one server per directory. The executable holds a process lock for offline commands and server operation.

## Feed a workflow

Publishing this source creates `inbox/receipts` on a subsequent scan.

```yaml
source: receipts
watch:
  recursive: true
  include: "*.csv"
  exclude: "draft-*"
  max_bytes: 8388608
  ready_marker: true
```

All watch settings are optional. Globs match the basename. Nested files keep their basename for downstream processing, so consider adding `{job}` to destination names. With markers enabled, write `batch.csv`, flush and close it, then create the regular file `batch.csv.ready`. Remove an old marker before reusing a path. Without markers, produce a file ending in `.part` and atomically rename within the directory after closing. The scanner skips hidden entries, links, non-UTF-8 paths, nonregular files and suffixes `.tmp`, `.part`, `.crdownload` and `.ready`. Each scan supports at most 100,000 directory entries and descends fewer than 32 levels.

Notifications accelerate reconciliation. The fallback interval is RELAY_POLL_SECONDS (1–86400, default 2), plus a 300 ms debounce and scan time. A file must retain size and modification time across observations at least two seconds apart and through ingestion. This heuristic can miss an in-progress transfer. Use producer handoff and immutable names for correctness. Treat mounted filesystems with coarse timestamps carefully. A blocked mount can delay other scans. Use trusted producers and restrict access to individual feed directories.

Deduplication covers workflow ID, source folder, relative path, modification time and size. Replacing the content while preserving those attributes can skip a new file. Touching a file can trigger a new job. Republishing the same workflow does not replay existing inputs. Importing another workflow pointing to the same folder processes those inputs independently. Relay retains originals. Rotate them externally only after confirming durable ingestion.

## Durability boundaries

1. Capture the published version. Stream into an exclusive temporary file in artifacts with a BLAKE3 digest. Sync the file before entering a write transaction.
2. Check idempotency, quota and queue depth under BEGIN IMMEDIATE. Insert the immutable artifact record, version-pinned job and deduplication key together. Publish without replacing a prior object. Sync the parent directory on Unix. Commit and only then return the job ID.
3. On startup remove abandoned staging files. Log unknown UUID objects and missing or size-mismatched registered artifacts. Preserve unknown objects for investigation. Compare with a verified backup before intervening. A crash before commit can leave an orphan. A crash after commit can lose the response, so retry an HTTP submission with the same idempotency key and bytes.
4. Verify the input digest before processing each attempt. Keep inputs until explicit offline pruning. Processors return either the same bytes or a new scratch file. For new files, the worker streams a separate managed copy through staging, checks quota and lease ownership under a write transaction and records job, attempt, node, checksum and distinct active parent IDs. The synced file is published before commit. Downstream processors receive its managed path. A pass-through or logical rename preserves the existing ID. Scratch remains outside backup and quota.
5. The worker commits the checkpoint, terminal step event and any derived output records in the same fenced write transaction. An interruption before commit can leave an unregistered file, which startup retains and reports. Retried jobs can reuse committed artifacts. Quarantine is a job state. Use the prune command to preview eligible completed inputs before applying offline expiry. Inspect scratch directories and hidden delivery staging files after abnormal termination.

RELAY_QUOTA_BYTES defaults to 100 GiB of registered artifacts. Staging, database, orphaned objects, scratch, sources and deliveries need additional free space. A free-space check reserves a nominal 32 MiB during staging. Concurrent writers can still exhaust disk space. Eight uploads can stage at once and new jobs face backpressure at 10,000 queued or retry-scheduled jobs.

## Execution

RELAY_WORKERS bounds active jobs (1–64, default 4). An atomic claim checks the candidate version's concurrency against all running jobs of that workflow. Pause blocks future claims and scanner pickup. Already running jobs continue. Each claim increments the attempt number and sets a random owner plus a 30-second lease. Workers renew every second. Step transitions and terminal writes require the current owner and an unexpired lease.

The server checks for expired leases every five seconds. Exclusive startup recovers all interrupted jobs immediately. Interrupted attempts count toward the configured limit. An exhausted interrupted job requires operator recovery. I/O failures use exponential backoff capped at 512 seconds plus 0–2 seconds of deterministic jitter. Exhaustion leads to failed status. Other unhandled errors quarantine the input. Manual retry starts a fresh attempt budget and retains the prior history.

Each successful node and each failure with an explicit failure route stores its active port, logical filename, branch variables, ordered input identifiers and output identifier for the pinned version. Automatic retries and restarts reuse these checkpoints within the current attempt budget. Relay verifies stored digests, derived lineage and graph ancestry before scheduling unfinished nodes. Damaged output bytes stop execution and quarantine the job. Restored steps appear in the new attempt timeline with a restoration message. The artifact stays associated with the attempt that created it. A delay interrupted before completion starts again at its full duration.

An interrupted external command or remote upload with a running event and no matching checkpoint enters recovery_required. Inspect external state before a manual retry. A manual retry starts a new checkpoint sequence from the original input, even when prior outputs exist. HTTPS receipts remain in effect. Older databases have no checkpoints for pre-upgrade steps. Drain the queue and reconcile incomplete jobs before upgrading.

Cancellation invalidates ownership and requests cooperative termination. Blocking operations can outlive cancellation and a delivery may already have been published. Reconcile output checksums and job events before retrying. By default a same-content collision succeeds and different content fails. Explicit overwrite can replace a newer file during replay. Use unique names for concurrent jobs and verify hard-link, rename and directory synchronization support on mounted filesystems.

For operator-configured SFTP and S3-compatible pickup, see [Remote hotfolders](remote-sources.md).

## Retention

With the service stopped and a verified backup, run `relay prune 30` to count eligible artifacts. The command accepts a positive integer in days. `relay prune 30 --apply` permanently removes input and derived bytes only where every referencing job is completed and older than that threshold. Workflow definitions, original checksums, deduplication identities and job history remain. Do not expect redelivery of an expired input by reusing its idempotency key. A persisted expiration mark precedes unlink. A directory sync precedes quota release. The next open completes pending removals. No automatic deletion is scheduled.
