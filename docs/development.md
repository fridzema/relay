# Development

With a clean checkout use stable Rust with rustfmt and Clippy, C build tools, Bun, Node 24, Git, OpenSSL and Chromium. Install cargo-audit and cargo-deny with Cargo. Node is used for build tools and synthetic tests. The production process is Rust.

```sh
rustup component add clippy rustfmt
cargo install --locked cargo-audit cargo-deny
(cd web && bun install --frozen-lockfile && bunx playwright install chromium)
scripts/check
scripts/container
```

The check script builds web assets before Cargo embeds them. Run `cargo build` after each production web build. For faster UI iteration run `cargo run -- serve` and `cd web && bun run dev` in different terminals. Use loopback access on the Vite server. Vite proxies /api to the Rust server. The first-setup Host check requires localhost or a loopback literal. Set RELAY_DATA to a new absolute directory for each independent instance.

The browser test launches an isolated process at 127.0.0.1:19876. Set RELAY_SHOTS=1 to update documentation screenshots. The lifecycle suite uses port 19879 and a local HTTPS receiver with a throwaway certificate. Keep connector environment variables unset in development unless running dedicated connector checks. Never test against real user files.

## Optional integration tests

Install rclone at /usr/bin/rclone and Poppler tools on Linux. Use the release binary. The SFTP test needs ssh-keygen. The TLS S3 fixture is isolated from application dependencies. It is an older test-only package and must bind only to loopback. Do not use the test service to store actual data.

```sh
bash tests/sftp.sh
fixture=$(mktemp -d)
npm install --prefix "$fixture" --ignore-scripts --no-audit --no-fund s3rver@3.7.1
PATH="$fixture/node_modules/.bin:$PATH" bash tests/s3.sh
```

## Benchmarks

```sh
cargo build --release --examples --locked
target/release/examples/history
target/release/examples/large_file
```

Both create disposable stores. The second requires 6 GiB free under TMPDIR. Compare throughput on the same host, filesystem, worker count and cache conditions. See verification.md for the workload definitions.

On Linux, `scripts/benchmark` also captures resource usage through Python's wait4. Python is optional for this measurement only. Run `node scripts/notices.mjs` after a dependency update and review the generated notices. The fallback license texts for uuid-simd and vsimd are from Nugine/simd revision d74c030d9dc4f3cae02146d1f497ff62726ef09a. The Vue devtools API license is from vuejs/vue-devtools v6.6.4.

`scripts/compose-smoke` checks the previously built relay:local image using an isolated project, a generated test-only volume and no published ports. It checks UID 10001, recreates the container and compares a stored marker before tearing down the test volume.

## Archive verification

On Linux run `scripts/package` and `scripts/package-smoke` from the repository root. The latter verifies the SHA-256 file, extracts into fresh temporary storage, validates the CSV example, queues a text normalization workflow through the CLI, starts the extracted server on loopback port 19881, checks readiness, embedded HTML and delivered file bytes, sends SIGTERM and runs the offline doctor.

## Native extensions

Run `cargo doc --locked --no-deps -p relay-sdk -p relay-text` to build the SDK reference and independent example documentation. The full workspace check includes their tests. The Rust executable and Docker build both resolve the local crates without a registry publication.
