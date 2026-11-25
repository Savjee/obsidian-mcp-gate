# --- Build the MCP server -----------------------------------------------------
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
    && cp target/release/obsidian-mcp /obsidian-mcp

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
