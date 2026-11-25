#!/bin/sh
# Runs two long-lived processes side by side and restarts either if it exits:
#   mcp   the MCP server (reads and writes /vault for AI agents)
#   sync  Obsidian Headless, which keeps /vault in sync with Obsidian Sync
set -eu

VAULT_PATH="${VAULT_PATH:-/vault}"

run_mcp() {
  while true; do
    obsidian-mcp serve || true
    echo "[mcp] exited, restarting in 2s"
    sleep 2
  done
}

# Until sync has been set up this waits quietly, so `setup-sync` can be run at any time.
run_sync() {
  hinted=0
  while true; do
    if ! ob sync-status --path "$VAULT_PATH" >/dev/null 2>&1; then
      if [ "$hinted" = 0 ]; then
        echo "[sync] Not set up yet. Open a terminal in this container and run: setup-sync"
        hinted=1
      fi
      sleep 5
    else
      hinted=0
      ob sync --continuous --path "$VAULT_PATH" 2>&1 | sed -u 's/^/[sync] /' || true
      echo "[sync] exited, restarting in 30s"
      sleep 30
    fi
  done
}

run_mcp &
run_sync &
wait
