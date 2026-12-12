FROM oven/bun:1 AS web
WORKDIR /app
COPY web/ .
RUN --mount=type=secret,id=ca if [ -f /run/secrets/ca ]; then export NODE_EXTRA_CA_CERTS=/run/secrets/ca; fi; bun install --frozen-lockfile && bun run build
FROM rust:1.100-bookworm AS builder
WORKDIR /src
RUN --mount=type=bind,target=/input --mount=type=bind,from=web,source=/app/dist,target=/assets --mount=type=cache,target=/src/target --mount=type=cache,target=/usr/local/cargo/registry --mount=type=secret,id=ca \
    set -eu; if [ -f /run/secrets/ca ]; then export CARGO_HTTP_CAINFO=/run/secrets/ca; fi; \
    cp -R /input/Cargo.* /input/crates /input/extensions /input/src /input/build.rs /input/migrations /input/docs .; \
    mkdir web; cp -R /assets web/dist; cargo build --release --locked; cp target/release/relay /relay
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/* && mkdir /data && chown 10001:10001 /data
COPY --from=builder /relay /usr/local/bin/
COPY LICENSE THIRD-PARTY-NOTICES.txt /usr/share/doc/relay/
ENV RELAY_DATA=/data RELAY_BIND=0.0.0.0:8787
USER 10001:10001
HEALTHCHECK CMD curl -fsS http://127.0.0.1:8787/api/v1/ready || exit 1
ENTRYPOINT ["relay"]
CMD ["serve"]
