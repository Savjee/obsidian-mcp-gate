import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import picomatch from "picomatch";

const NAME_RE = /^[A-Za-z0-9_-]{1,64}$/;

function hash(token) {
  return createHash("sha256").update(token).digest("hex");
}

/**
 * Keys live in a JSON file: [{ name, hash, read, write, created }].
 * Only the SHA-256 of each key is stored; keys are 256-bit random, so a plain
 * hash is sufficient. The file is re-read whenever it changes, so the CLI can
 * add or revoke keys while the server is running.
 */
export class KeyStore {
  #mtime = -1;
  #keys = [];

  constructor(file) {
    this.file = file;
  }

  list() {
    let stat;
    try {
      stat = fs.statSync(this.file);
    } catch (err) {
      if (err.code === "ENOENT") return [];
      throw err;
    }
    if (stat.mtimeMs !== this.#mtime) {
      this.#keys = JSON.parse(fs.readFileSync(this.file, "utf8")).keys ?? [];
      this.#mtime = stat.mtimeMs;
    }
    return this.#keys;
  }

  /** Returns the key entry matching a bearer token, or null. */
  find(token) {
    if (!token) return null;
    const wanted = Buffer.from(hash(token), "hex");
    let found = null;
    for (const key of this.list()) {
      const candidate = Buffer.from(key.hash, "hex");
      if (candidate.length === wanted.length && timingSafeEqual(candidate, wanted)) found = key;
    }
    return found;
  }

  #save(keys) {
    fs.mkdirSync(path.dirname(this.file), { recursive: true, mode: 0o700 });
    const tmp = `${this.file}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify({ keys }, null, 2) + "\n", { mode: 0o600 });
    fs.renameSync(tmp, this.file);
    this.#mtime = -1;
  }

  /** Creates a key and returns the plaintext token (shown once, never stored). */
  add(name, { read = [], write = [] }) {
    if (!NAME_RE.test(name)) throw new Error("Name must be 1-64 characters: letters, digits, _ or -");
    const keys = this.list();
    if (keys.some((k) => k.name === name)) throw new Error(`Key "${name}" already exists`);
    if (read.length === 0 && write.length === 0) {
      throw new Error("Give the key at least one --read or --write pattern");
    }
    for (const glob of [...read, ...write]) {
      if (!glob.trim()) throw new Error("Empty pattern");
      picomatch(glob); // throws on a malformed pattern
    }
    const token = `obs_${randomBytes(32).toString("base64url")}`;
    this.#save([...keys, { name, hash: hash(token), read, write, created: new Date().toISOString() }]);
    return token;
  }

  /** Replaces the secret of an existing key, keeping its permissions. */
  rotate(name) {
    const keys = this.list();
    const key = keys.find((k) => k.name === name);
    if (!key) throw new Error(`No key named "${name}"`);
    const token = `obs_${randomBytes(32).toString("base64url")}`;
    this.#save(keys.map((k) => (k === key ? { ...k, hash: hash(token) } : k)));
    return token;
  }

  revoke(name) {
    const keys = this.list();
    if (!keys.some((k) => k.name === name)) throw new Error(`No key named "${name}"`);
    this.#save(keys.filter((k) => k.name !== name));
  }
}
