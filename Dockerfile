# --- Build the MCP server -----------------------------------------------------
# Runs on the build machine's own architecture and cross-compiles for the
# target one, so an arm64 image does not compile Rust under emulation.
FROM --platform=$BUILDPLATFORM rust:1-bookworm AS build
ARG TARGETARCH
WORKDIR /src
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) arch=x86_64;  debarch=amd64 ;; \
      arm64) arch=aarch64; debarch=arm64 ;; \
      *) echo "Unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    echo "$arch-unknown-linux-gnu" > /rust-target; \
    rustup target add "$arch-unknown-linux-gnu"; \
    : > /rust-linker; \
    if [ "$(uname -m)" != "$arch" ]; then \
      apt-get update; \
      apt-get install -y --no-install-recommends "gcc-$(echo "$arch" | tr _ -)-linux-gnu" "libc6-dev-$debarch-cross"; \
      rm -rf /var/lib/apt/lists/*; \
      echo "$arch-linux-gnu-gcc" > /rust-linker; \
    fi
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,id=cargo-target-$TARGETARCH,target=/src/target \
    set -eu; \
    target="$(cat /rust-target)"; \
    if [ -s /rust-linker ]; then \
      export "CARGO_TARGET_$(echo "$target" | tr a-z- A-Z_)_LINKER=$(cat /rust-linker)"; \
    fi; \
    cargo build --release --locked --target "$target"; \
    cp "target/$target/release/obsidian-mcp" /obsidian-mcp

# --- Runtime image ------------------------------------------------------------
FROM node:22-bookworm-slim

ARG OBSIDIAN_HEADLESS_VERSION=0.0.14

ENV VAULT_PATH=/vault \
    XDG_CONFIG_HOME=/config \
    PORT=3000

RUN apt-get update && apt-get install -y --no-install-recommends tini \
    && rm -rf /var/lib/apt/lists/*

# Obsidian Headless: the official sync client, provides the `ob` command.
# It is a Node package, which is why the runtime image is a Node image.
RUN npm install -g "obsidian-headless@${OBSIDIAN_HEADLESS_VERSION}" && npm cache clean --force

COPY --from=build /obsidian-mcp /usr/local/bin/obsidian-mcp
COPY docker/ /opt/obsidian-mcp/
RUN chmod +x /opt/obsidian-mcp/*.sh \
    && ln -s /opt/obsidian-mcp/setup-sync.sh /usr/local/bin/setup-sync \
    && printf '#!/bin/sh\nexec obsidian-mcp keys "$@"\n' > /usr/local/bin/keys \
    && chmod +x /usr/local/bin/keys \
    && mkdir -p /vault /config \
    && chown node:node /vault /config

USER node
VOLUME ["/vault", "/config"]
EXPOSE 3000

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s \
    CMD node -e "fetch('http://127.0.0.1:'+process.env.PORT+'/healthz').then(r=>process.exit(r.ok?0:1),()=>process.exit(1))"

ENTRYPOINT ["tini", "-g", "--", "/opt/obsidian-mcp/entrypoint.sh"]
