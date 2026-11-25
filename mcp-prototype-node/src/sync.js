import { spawn } from "node:child_process";

const RETRY_MS = 30_000;

/**
 * Keeps `ob sync --continuous` running next to the MCP server. Until the vault
 * has been logged in and set up (see README), `ob` exits immediately and we
 * simply retry, so setup can be done with `docker compose exec` at any time.
 */
export function startSync(vaultPath) {
  const state = { running: false, lastExit: null };
  let child = null;
  let timer = null;
  let stopped = false;
  let hinted = false;

  function run() {
    if (stopped) return;
    const startedAt = Date.now();
    child = spawn("ob", ["sync", "--continuous", "--path", vaultPath], { stdio: ["ignore", "pipe", "pipe"] });
    state.running = true;
    const forward = (stream, write) =>
      stream.on("data", (chunk) => {
        for (const line of chunk.toString().split("\n")) if (line.trim()) write(`[sync] ${line}`);
      });
    forward(child.stdout, console.log);
    forward(child.stderr, console.error);

    const onEnd = (reason) => {
      if (!state.running) return;
      state.running = false;
      state.lastExit = { reason, at: new Date().toISOString() };
      if (stopped) return;
      if (Date.now() - startedAt < 10_000 && !hinted) {
        hinted = true;
        console.error(
          "[sync] Sync is not running yet. If this is a fresh install, run:\n" +
            "[sync]   docker compose exec obsidian-mcp ob login\n" +
            `[sync]   docker compose exec obsidian-mcp ob sync-setup --vault "<vault name>" --path ${vaultPath}`,
        );
      }
      console.error(`[sync] stopped (${reason}); retrying in ${RETRY_MS / 1000}s`);
      timer = setTimeout(run, RETRY_MS);
    };
    child.on("error", (err) => onEnd(err.message));
    child.on("exit", (code, signal) => onEnd(signal ?? `exit code ${code}`));
  }

  run();

  return {
    state,
    stop() {
      stopped = true;
      clearTimeout(timer);
      child?.kill("SIGTERM");
    },
  };
}
