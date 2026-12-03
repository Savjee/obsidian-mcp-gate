<p align="center"><img src="docs/logo.svg" width="80" alt="obsidian-mcp-gate logo"></p>

# obsidian-mcp-gate

One Docker container that gives AI agents controlled access to an Obsidian vault:

- **Obsidian Headless** (`ob`) keeps a copy of the vault in sync through Obsidian Sync, without the desktop app.
- **An MCP server**, written in Rust, lets agents read, search and write that copy.
- **API keys with path permissions** decide what each agent may do.

You need Docker and an [Obsidian Sync](https://obsidian.md/sync) subscription.

![Architecture: an AI agent talks MCP to the gate inside the Docker container; the gate and Obsidian Headless share /vault; Obsidian Headless syncs with Obsidian Sync](docs/architecture.svg)

## Quick start

```bash
docker run -d --name obsidian-mcp-gate --restart unless-stopped \
  -p 127.0.0.1:3000:3000 \
  -v obsidian-vault:/vault -v obsidian-config:/config \
  ghcr.io/savjee/obsidian-mcp-gate:latest

# 1. Connect the vault to Obsidian Sync (once)
docker exec -it obsidian-mcp-gate setup-sync               # log in, list your remote vaults
docker exec -it obsidian-mcp-gate setup-sync "My Vault"    # connect and start syncing

# 2. Create keys
docker exec obsidian-mcp-gate keys add reader --read '**'
docker exec obsidian-mcp-gate keys add inbox-writer --read 'Projects/**' --write 'Projects/Inbox/**'
```

Each `keys add` prints the key once; only its hash is stored. Follow the sync with `docker logs -f obsidian-mcp-gate`.

The port is published on `127.0.0.1` only. Keys travel in an HTTP header, so put HTTPS in front (a reverse proxy such as Caddy or Traefik, or Tailscale) before reaching it from another machine. Keep both volumes: `/vault` holds the notes; `/config` holds the Obsidian login, sync state, keys and audit log.

To build the image yourself instead, clone this repository and run `docker compose up -d --build`; the commands above then become `docker compose exec obsidian-mcp ...`.

## Connecting an agent

The endpoint is `/mcp` (Streamable HTTP), with the key as a bearer token. For Claude Code:

```bash
claude mcp add --transport http obsidian http://localhost:3000/mcp \
  --header "Authorization: Bearer obs_..."
```

Any MCP client that supports Streamable HTTP and custom headers works the same way.

## Keys and permissions

```
keys add <name> [--read <glob>]... [--write <glob>]...
keys list
keys rotate <name>     # new secret, same permissions
keys revoke <name>
```

- Patterns are globs relative to the vault root: `**` (everything), `Projects/**`, `Journal/2026-*.md`. `*` stays within one folder, `**` crosses folders.
- Everything is denied unless a pattern allows it.
- Read and write are independent. `--write` without `--read` gives a drop box: the agent can add notes but not read them.
- Changes apply immediately, without a restart.
- Hidden folders (`.obsidian`, `.trash`, ...) and symlinks are never accessible, whatever the patterns say.
- A key without write patterns does not get the write tools at all.
- Search results and file listings only include files the key may read.
- Every MCP request is logged with its key name, to the container logs and `/config/mcp/audit.log`. Note contents and secrets never are.

## Tools

| Tool | What it does | Needs |
|---|---|---|
| `get_permissions` | Shows what this key may read and write. | – |
| `list_files` | Files in a folder, optionally recursive. | read |
| `read_note` | Full text of a note. | read |
| `search` | Finds notes by text, frontmatter properties and/or tag. | read |
| `write_note` | Creates a note; replaces an existing one only with `overwrite: true`. | write |
| `append_note` | Adds text to the end of a note, creating it if needed. | write |
| `edit_note` | Replaces an exact piece of text. | read + write |
| `delete_note` | Deletes one file by its exact path; no wildcards, no folders. Obsidian Sync keeps it in its version history. | read + write |

### Search

All filters are optional, at least one of `text`, `properties`, `tag` is required, and all given filters must match:

```json
{ "text": "quarterly plan", "properties": { "status": "active" }, "tag": "idea", "folder": "Projects" }
```

- **`text`**: case-insensitive; matches lines in notes and file paths.
- **`properties`**: frontmatter values, compared as text ignoring case, so `"3"` matches `3`.
  - A list property matches if it contains the value.
  - `null` only requires the property to exist.
- **`tag`**: with or without `#`; finds tags in the `tags` property and `#tags` in the text. `project` also finds `#project/work`.
- **`limit`**: maximum result lines, default 50, at most 200.

Results are `path:line: text` for text matches, otherwise one path per line.
Every search reads the files it is allowed to see; there is no index.

## Environment variables

| Variable | Default | Meaning |
|---|---|---|
| `HOST` | `0.0.0.0` | Address the MCP server listens on. |
| `PORT` | `3000` | Port of the MCP server. |
| `VAULT_PATH` | `/vault` | Folder that holds the vault. |
| `KEYS_FILE` | `/config/mcp/keys.json` | Where the keys are stored. |
| `AUDIT_FILE` | `/config/mcp/audit.log` | Where the audit log is written. |
| `SYNC_DEVICE_NAME` | `obsidian-mcp` | Name of this client in Obsidian Sync's version history (used by `setup-sync`). |

## Development

The server is a Rust crate in `src/`; start reading at `src/lib.rs`, which lists the modules.

With Rust installed ([rustup.rs](https://rustup.rs)):

```bash
cargo test
cargo run -- --keys-file ./dev/keys.json keys add me --read '**' --write '**'
cargo run -- --keys-file ./dev/keys.json serve --vault-path ./some-vault --audit-file ./dev/audit.log
```

Without Rust installed, run the tests in Docker:

```bash
docker run --rm -v "$PWD":/src -w /src rust:1-bookworm cargo test
```
