ARG DEPENDENCY_DOCKER_REGISTRY=docker.io
FROM ${DEPENDENCY_DOCKER_REGISTRY}/library/rust:1.98.1-bookworm AS build
ARG CARGO_REGISTRIES_CRATES_IO_INDEX=sparse+https://index.crates.io/
RUN if [ "$CARGO_REGISTRIES_CRATES_IO_INDEX" != "sparse+https://index.crates.io/" ]; then \
      mkdir -p "$CARGO_HOME"; \
      printf '%s\n' \
        '[source.crates-io]' \
        'replace-with = "dependency-proxy"' \
        '[source.dependency-proxy]' \
        "registry = \"$CARGO_REGISTRIES_CRATES_IO_INDEX\"" \
        > "$CARGO_HOME/config.toml"; \
    fi
WORKDIR /workspace
COPY Cargo.toml Cargo.lock build.rs ./
COPY proto ./proto
COPY src ./src
RUN --mount=type=cache,id=rustnative-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=rustnative-target,target=/workspace/target \
    cargo build --locked --release --bins \
    && cp target/release/orderservice /orderservice \
    && cp target/release/inventoryservice /inventoryservice

FROM ${DEPENDENCY_DOCKER_REGISTRY}/library/debian:bookworm-slim AS runtime
ARG DEPENDENCY_APT_DEBIAN_URL=
ARG DEPENDENCY_APT_DEBIAN_SECURITY_URL=
RUN if [ -n "${DEPENDENCY_APT_DEBIAN_URL}${DEPENDENCY_APT_DEBIAN_SECURITY_URL}" ]; then \
      find /etc/apt -type f \( -name '*.list' -o -name '*.sources' \) -exec sed -i \
        -e "s|http://deb.debian.org/debian-security|${DEPENDENCY_APT_DEBIAN_SECURITY_URL}|g" \
        -e "s|http://deb.debian.org/debian|${DEPENDENCY_APT_DEBIAN_URL}|g" {} +; \
    fi
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

FROM runtime AS inventoryservice
COPY --from=build /inventoryservice /usr/local/bin/service
ENTRYPOINT ["/usr/local/bin/service"]

FROM runtime AS orderservice
COPY --from=build /orderservice /usr/local/bin/service
ENTRYPOINT ["/usr/local/bin/service"]
