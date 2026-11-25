import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import { Grant } from "./acl.js";
import { KeyStore } from "./keys.js";
import { registerTools } from "./tools.js";
import { Vault } from "./vault.js";

const MAX_BODY_BYTES = 10 * 1024 * 1024;

function sendJson(res, status, body, headers = {}) {
  res.writeHead(status, { "content-type": "application/json", ...headers });
  res.end(JSON.stringify(body));
}

async function readJson(req) {
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > MAX_BODY_BYTES) throw Object.assign(new Error("Request body too large"), { status: 413 });
    chunks.push(chunk);
  }
  try {
    return JSON.parse(Buffer.concat(chunks).toString("utf8"));
  } catch {
    throw Object.assign(new Error("Invalid JSON"), { status: 400 });
  }
}

function createAudit(file) {
  if (file) fs.mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 });
  return (entry) => {
    const line = JSON.stringify({ ts: new Date().toISOString(), ...entry });
    console.log(`[audit] ${line}`);
    if (file) fs.appendFile(file, line + "\n", { mode: 0o600 }, () => {});
  };
}

/**
 * Starts the HTTP server. Every MCP request is authenticated with a bearer key
 * and served by a fresh, stateless MCP server that only has the tools and paths
 * that key is allowed, so revoking or changing a key takes effect immediately.
 */
export function createServer({ vaultPath, keysFile, auditFile, syncState }) {
  const vault = new Vault(vaultPath);
  const keys = new KeyStore(keysFile);
  const audit = createAudit(auditFile);

  return http.createServer(async (req, res) => {
    try {
      const { pathname } = new URL(req.url, "http://localhost");

      if (pathname === "/healthz") {
        return sendJson(res, 200, { ok: true, sync: syncState ?? "disabled" });
      }
      if (pathname !== "/mcp") return sendJson(res, 404, { error: "Not found" });

      const token = /^Bearer\s+(\S+)$/i.exec(req.headers.authorization ?? "")?.[1];
      const key = keys.find(token);
      if (!key) {
        audit({ key: null, event: "auth_failed", ip: req.socket.remoteAddress });
        return sendJson(res, 401, { error: "Missing or invalid API key" }, { "www-authenticate": "Bearer" });
      }
      if (req.method !== "POST") {
        return sendJson(res, 405, { error: "This server is stateless; use POST" }, { allow: "POST" });
      }

      const body = await readJson(req);
      const grant = new Grant(key);
      const server = new McpServer(
        { name: "obsidian-vault", version: "0.1.0" },
        {
          instructions:
            "Access to an Obsidian vault of Markdown notes. Paths are relative to the vault root. " +
            "This API key is limited to certain paths; call get_permissions to see them.",
        },
      );
      registerTools(server, grant, vault, audit);
      const transport = new StreamableHTTPServerTransport({ sessionIdGenerator: undefined });
      res.on("close", () => {
        transport.close();
        server.close();
      });
      await server.connect(transport);
      await transport.handleRequest(req, res, body);
    } catch (err) {
      if (!err.status) console.error("[mcp] request failed:", err);
      if (!res.headersSent) sendJson(res, err.status ?? 500, { error: err.status ? err.message : "Internal error" });
      else res.end();
    }
  });
}
