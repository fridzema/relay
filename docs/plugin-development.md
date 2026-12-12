# Native processors and workflow language

Relay currently builds trusted Rust extensions into the server. They run with the server's permissions. Manifest version 1.0.0 describes the configuration and capabilities of each processor at `GET /api/v1/processors`. There is no dynamic loader, isolated process runtime, stable binary SDK or WebAssembly sandbox.

## Write a processor

1. Follow [the streaming line counter](../src/engine/line_count.rs). It takes a reader supplied by the adapter, handles partial reads and returns a typed result. Keep parsing logic independent of disk paths and Tokio. Put byte, record and output limits on operations with variable expansion.
2. Register a unique kind in [the registry](../src/engine/registry.rs). Supply name, category, description, required keys and JSON Schema properties. Unknown keys fail validation. Include any custom restrictions in `validate`. Existing published workflows resolve kinds by name, so assign a new kind whenever behavior changes incompatibly.
3. Add a matching adapter in [the processor dispatcher](../src/engine/processors.rs). The adapter receives immutable input references and branch-local metadata. It may attach variables, update the logical name or write a new result to the supplied unique scratch path. Never mutate the input path. Return concise, non-sensitive status details. Return an I/O error for retryable failures and a domain error for invalid data. Check cancellation before irreversible effects.
4. Exercise the new kind in `manifest_processors` and add specific positive and negative tests. Run `cargo test --lib engine::`. Rebuild the server for registration to take effect.

For a new source, extend the typed workflow model and scanner in `src/store`, pass bytes through durable ingestion and use a stable deduplication key. Define the remote acknowledgement protocol before enabling a connector. Add destinations as processors with explicit publication permissions. Reconcile previously published data on replay and test interruption at each publication boundary.

## Workflow schema 1

Use the [structural schema](workflow.schema.json) for YAML or JSON after decoding. The Rust validator additionally checks UTF-8 byte lengths, graph semantics, watch globs and processor configuration against installed manifests. [CSV conversion](../examples/csv.yaml), [distribution](../examples/distribute.json) and [conditional delivery](../examples/route.yaml) are executable examples.

Each node receives one file. One entry node receives the original input. Graph positions have no effect on execution. Relay processes ready layers with up to `concurrency` nodes per job and four blocking processor slots across jobs. Each node has a wall-clock timeout in seconds including processor queueing. The default is 300. A branch follows every edge matching the output port. A failed node forwards the unchanged input along failure edges. A failure is handled if a failure edge exists. A condition mismatch follows these same rules. Unhandled failures allow sibling paths to finish. Permanent errors take precedence over transient errors when selecting the job outcome.

A join waits for every predecessor to settle. Inactive paths are skipped. With zero active inputs the join is skipped. The first active predecessor by lexicographic node ID supplies name, variables and content. The explicit merge processor concatenates all active files in that order without separators. This is byte concatenation, so only use it on suitable formats.

Templates in destination paths, rename, set and condition accept `{job}`, `{name}`, `{stem}`, `{ext}` and branch variables. Variable values are never recursively evaluated. Metadata supplies `{size}`, `{mime}`, `{hash}`. Image metadata adds `{width}` and `{height}`. Line count adds `{lines}`. Metadata describes the file at that step and remains unchanged until refreshed. MIME is inferred by extension. Do not rely on it for content security.

## Operational bounds

- Managed inputs are unchanged. The worker registers each new file as a derived artifact and tracks its distinct input IDs before downstream steps run. Use deliver for an independent destination copy. Step records are diagnostic checkpoints. Retries replay the entire graph against the original input.
- Deliver requires a trusted, private outbox with directory sync support. It writes and syncs a temporary sibling, verifies BLAKE3, then hard-links without replacement by default. Existing identical bytes count as delivered. Different bytes cause a permanent collision. Explicit overwrite uses rename and can replace unrelated files. Avoid concurrent writes to the same name. Delivery paths and digests appear in step history.
- Timeout or cancellation can leave blocking work finishing in the background. Cancellation races with final publication. Check destination receipts and files before retrying. A crash may leave hidden staging files. Use a separate storage quota for scratch and outbox space.
- Data parsing is limited to 2 MiB. CSV accepts UTF-8, unique headers, at most 256 columns and 100,000 cells. CSV-to-JSON treats all values as strings. JSON-to-CSV preserves strings including spreadsheet formulas. Treat output as untrusted. XML checks element structure and rejects DTDs. Inline JSON Schema excludes dollar-prefixed keys, patterns, patternProperties and uniqueItems.
- Image processing supports PNG, JPEG and WebP up to 32 MiB encoded and 16 million pixels. Extraction supports one regular ZIP entry, at most 8 MiB compressed archive and 32 MiB expanded. Merge accepts up to 512 MiB total. These limits are per operation. They do not bound aggregate temporary storage or all decoder allocations.

## Registered command profiles on Unix

External programs are opt-in. The **deployment administrator** sets `RELAY_TOOLS` to an absolute path to a private JSON file and restarts Relay. Set it for local validation commands too. Only register programs you trust to process every file accepted by Relay. Give the service read access but reserve write access to the profile, executable and parent directories for a trusted operator. Treat changes as code deployment. Keep versioned aliases immutable across upgrades and back up the profiles separately.

```json
{
  "copy_v1": {
    "program": "/bin/cp",
    "args": ["{input}", "result.bin"],
    "output": "result.bin",
    "timeout": 30
  }
}
```

A node with `kind: exec.copy_v1` accepts empty configuration. Any workflow author can select any registered profile. Relay directly invokes the absolute executable with fixed arguments from the deployment file. Only whole arguments `{input}` and `{inputs}` expand. They supply a safe generated basename for the first input or separate arguments for every active input in predecessor ID order. No user filenames or workflow variables enter the command. The process receives scratch copies of the input files in its working directory and no stdin. The original managed input is forwarded if no output is registered. Otherwise exactly one named regular file in that directory is accepted, limited to 512 MiB after exit. Avoid profiles that rely on a filename extension for format detection.

The environment starts empty. Optional `env` lists environment names inherited from the service. Missing variables, invalid profile settings or unavailable executables exclude a command from registration. Never put secrets in argument arrays. Exit status is recorded. Optional `capture: true` persists the first 2048 bytes of each output stream in the step receipt and cannot be combined with environment forwarding. Capture can disclose file content and metadata. Leave it off for sensitive files. Timeouts apply both at the workflow node and the command profile. Unix cancellation sends SIGKILL to the process group. Never register tools that launch background workers.

**There is no sandbox.** A program runs with the service identity and can access service data, secrets, other filesystem locations and the network. A compromised program can escape a process group. Do not register shells, script interpreters or utilities that can interpret file contents as commands. Apply OS-level isolation, resource limits and a dedicated scratch filesystem. Keep binaries patched and avoid handling untrusted formats with unsafe tools.

### Optional PDF profiles

[Poppler profiles](../examples/poppler-tools.json) assume the distribution's `pdfinfo`, `pdfseparate` and `pdfunite` in `/usr/bin`. Install separately. The Relay image does not bundle these programs. When enabled with this profile, `exec.pdf_info_v1` reports metadata including page count in captured stdout, subject to truncation. `exec.pdf_first_page_v1` extracts page 1. Register distinct fixed page profiles for additional pages. `exec.pdf_merge_v1` combines incoming files in predecessor ID order. These profiles return a single file per invocation. They provide no automatic fan-out across an unknown number of pages.

```sh
RELAY_TOOLS="$PWD/examples/poppler-tools.json" relay serve
```

## SFTP and S3-compatible transfers

Install a trusted rclone binary at `/usr/bin/rclone` on Linux. Relay invokes it directly and supplies configuration through a cleared child environment. Regular rclone configuration files are ignored. Set `RELAY_REMOTES` to an absolute path to a private JSON file like this and restart the service.

```json
{
  "ARCHIVE": {"kind":"s3","prefix":"example-bucket/outgoing","upload":true},
  "PARTNER": {"kind":"sftp","prefix":"incoming","pickup":"partner","download":"catalog.csv"}
}
```

Profile names consist of 2–32 uppercase ASCII letters. Set the following service environment variables, replacing ARCHIVE and PARTNER with your chosen names. Inject credentials using the service manager. Keep them out of source control, process arguments, exported definitions and shared logs.

| Backend | Required variables | Optional variables |
| --- | --- | --- |
| S3 | `RELAY_ARCHIVE_PROVIDER` such as `AWS` or `Other`, `RELAY_ARCHIVE_ACCESS_KEY_ID`, `RELAY_ARCHIVE_SECRET_ACCESS_KEY` | `RELAY_ARCHIVE_REGION`, `RELAY_ARCHIVE_ENDPOINT` with HTTPS, `RELAY_ARCHIVE_SESSION_TOKEN` |
| SFTP | `RELAY_PARTNER_HOST`, `RELAY_PARTNER_USER`, `RELAY_PARTNER_KEY_FILE` and `RELAY_PARTNER_KNOWN_HOSTS_FILE` using absolute paths | `RELAY_PARTNER_PORT` |

Use an operator-verified known_hosts file and a dedicated key that rclone can read without prompting. Remote shell support is disabled. Credentials should permit only the required prefix and transfer direction. Upload also needs read access for verification. Restrict network egress at the OS level. Any workflow author can select an enabled transfer. Local validation needs the same operator configuration. Invalid settings disable remote registration. Availability indicates local configuration only. Exercise a synthetic transfer against each intended service before connecting real sources.

- [Remote pickup](remote-sources.md) links a remote prefix to one unique local source name. Publish a workflow with `source: partner` for the example. Use a relative SFTP directory under the user's home or a bucket followed by optional S3 prefix components.
- `kind: download.PARTNER` replaces the current file with the fixed object `incoming/catalog.csv` in job scratch space. It checks the remote size and rejects objects over 512 MiB. Use immutable remote object names to make retries reproducible.
- `kind: upload.ARCHIVE` publishes to `example-bucket/outgoing/<job>/<node>/<filename>`. Prefix components and upload names use ASCII letters, numbers, underscores, dots and hyphens, at most 128 bytes and no leading dot. Rename incompatible files upstream. Both node types take empty configuration.
- Upload uses rclone immutable and ignore-existing options. Relay downloads the resulting object to compare a streaming BLAKE3 digest and records the job key and hash. An interrupted write may leave a partial object, particularly on SFTP. A mismatch fails without replacing it. Reconcile such objects manually before retry. Use a dedicated namespace with one writer. Remote systems may lack atomic create-if-absent semantics, so concurrent external writers are unsafe.
- Automated tests exercise rclone's local backend with synthetic data. The loopback fixtures described in development.md also check SFTP with pinned keys and an S3-compatible HTTPS endpoint. Test each real provider separately.
