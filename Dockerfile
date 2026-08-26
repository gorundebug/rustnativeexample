FROM rust:1.97-bookworm AS build
ARG CARGO_REGISTRIES_CRATES_IO_INDEX=https://github.com/rust-lang/crates.io-index
ENV CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse \
    CARGO_REGISTRIES_CRATES_IO_INDEX=${CARGO_REGISTRIES_CRATES_IO_INDEX}
WORKDIR /workspace
COPY Cargo.toml Cargo.lock build.rs ./
COPY proto ./proto
COPY src ./src
RUN --mount=type=cache,id=rustnative-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=rustnative-target,target=/workspace/target \
    cargo build --locked --release --bins \
    && cp target/release/orderservice /orderservice \
    && cp target/release/inventoryservice /inventoryservice

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

FROM runtime AS inventoryservice
COPY --from=build /inventoryservice /usr/local/bin/service
ENTRYPOINT ["/usr/local/bin/service"]

FROM runtime AS orderservice
COPY --from=build /orderservice /usr/local/bin/service
ENTRYPOINT ["/usr/local/bin/service"]
