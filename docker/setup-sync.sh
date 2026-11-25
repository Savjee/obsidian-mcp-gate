#!/bin/sh
# One-time setup of Obsidian Sync for this container.
#   setup-sync                  log in and list your remote vaults
#   setup-sync "<vault name>"   connect /vault to that remote vault and start syncing
set -eu

ob login

if [ $# -eq 0 ]; then
  echo
  ob sync-list-remote
  echo
  echo 'Now run: setup-sync "<vault name>"'
  exit 0
fi

ob sync-setup --vault "$1" --path "${VAULT_PATH:-/vault}" --device-name "${SYNC_DEVICE_NAME:-obsidian-mcp}"

echo
echo "Done. Syncing starts within a few seconds; follow it in the container logs."
