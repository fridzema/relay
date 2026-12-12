# 003 · Checkpoint ownership and replay

A retry sequence begins at the first attempt or explicit operator retry. A job, sequence and node identify one committed checkpoint. The pinned workflow version and producing attempt remain auditable. Completing an active node commits its event, branch state and artifact registration in one SQLite transaction. Lease fencing applies even to pass-through nodes. File publication precedes commit, so unknown objects remain recoverable after a crash.

The engine validates checkpoint ancestry before launching more processors. The store verifies every distinct reused file with BLAKE3. This spends read bandwidth on restart to avoid reusing corrupt output. Skips are reconstructed from settled active ports. A missing unfinished predecessor cannot supply a partial join. Manual retries intentionally discard the active checkpoint sequence and retain historical records.

External effects are outside the SQL transaction. Registered executables and remote uploads may have acted after their running event. Automatic redispatch stops if the outcome is unknown. This can require human review even for a crash just before the actual call. HTTPS uses its own durable receipt. Local delivery still depends on collision policy and destination behavior. Exactly-once external delivery is unsupported.
