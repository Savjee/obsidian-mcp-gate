import path from "node:path";

const configDir = process.env.XDG_CONFIG_HOME || "/config";

export const config = {
  port: Number(process.env.PORT || 3000),
  host: process.env.HOST || "0.0.0.0",
  vaultPath: process.env.VAULT_PATH || "/vault",
  keysFile: process.env.KEYS_FILE || path.join(configDir, "mcp", "keys.json"),
  auditFile: process.env.AUDIT_FILE || path.join(configDir, "mcp", "audit.log"),
  syncEnabled: process.env.SYNC_ENABLED !== "false",
};
