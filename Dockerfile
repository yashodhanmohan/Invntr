# syntax=docker/dockerfile:1

FROM rust:latest AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY crates/protocol ./crates/protocol
COPY crates/portable-math ./crates/portable-math
COPY crates/scene ./crates/scene
COPY crates/registry-core ./crates/registry-core
RUN cargo build --release --bin invntr

FROM debian:bookworm-slim
LABEL io.modelcontextprotocol.server.name="io.github.yashodhanmohan/invntr"
LABEL org.opencontainers.image.source="https://github.com/yashodhanmohan/Invntr"
LABEL org.opencontainers.image.licenses="MIT OR Apache-2.0"

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/invntr /usr/local/bin/invntr

WORKDIR /workspace
RUN invntr init
ENV INVNTR_LAB=/workspace/lab

ENTRYPOINT ["invntr", "mcp", "--max-inline-tools=20"]
