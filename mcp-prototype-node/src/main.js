import { config } from "./config.js";
import { createServer } from "./server.js";
import { startSync } from "./sync.js";

const sync = config.syncEnabled ? startSync(config.vaultPath) : null;
const server = createServer({ ...config, syncState: sync?.state });

server.listen(config.port, config.host, () => {
  console.log(`[mcp] listening on http://${config.host}:${config.port}/mcp (vault: ${config.vaultPath})`);
});

for (const signal of ["SIGTERM", "SIGINT"]) {
  process.on(signal, () => {
    sync?.stop();
    server.close(() => process.exit(0));
    setTimeout(() => process.exit(0), 3000).unref();
  });
}
