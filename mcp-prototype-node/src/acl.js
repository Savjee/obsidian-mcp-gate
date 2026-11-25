import picomatch from "picomatch";

/** An error whose message is safe and useful to show to the calling agent. */
export class VaultError extends Error {}

/**
 * Turn a caller-supplied path into a clean vault-relative path ("a/b/c.md").
 * Rejects anything that could escape the vault or reach hidden folders
 * (.obsidian, .trash, .git, ...), which are never accessible through MCP.
 */
export function normalizeRel(input, { allowRoot = false } = {}) {
  if (typeof input !== "string") throw new VaultError("Path must be a string");
  if (input.includes("\0")) throw new VaultError("Path contains a NUL byte");
  const parts = input
    .replaceAll("\\", "/")
    .split("/")
    .filter((p) => p !== "" && p !== ".");
  if (parts.includes("..")) throw new VaultError('Path may not contain ".."');
  if (parts.some((p) => p.startsWith("."))) {
    throw new VaultError("Hidden (dot-prefixed) files and folders are not accessible");
  }
  if (parts.length === 0 && !allowRoot) throw new VaultError("Path is required");
  return parts.join("/");
}

function matcher(globs) {
  return globs.length ? picomatch(globs, { dot: true }) : () => false;
}

/** The permissions of one API key. Deny by default; read and write are independent. */
export class Grant {
  constructor({ name, read = [], write = [] }) {
    this.name = name;
    this.read = read;
    this.write = write;
    this.canRead = matcher(read);
    this.canWrite = matcher(write);
  }

  assertRead(rel) {
    if (!this.canRead(rel)) {
      throw new VaultError(`Permission denied: key "${this.name}" may not read "${rel}"`);
    }
  }

  assertWrite(rel) {
    if (!this.canWrite(rel)) {
      throw new VaultError(`Permission denied: key "${this.name}" may not write "${rel}"`);
    }
  }
}
