import fs from "node:fs/promises";
import path from "node:path";
import { VaultError, normalizeRel } from "./acl.js";

const MAX_FILE_BYTES = 5 * 1024 * 1024;
const TEXT_EXTENSIONS = new Set([".md", ".canvas", ".base", ".txt", ".csv", ".json"]);

/**
 * File operations on the vault. Every method takes the caller's Grant and
 * checks it before touching the filesystem, so a denied path reveals nothing
 * about whether the file exists.
 */
export class Vault {
  constructor(root) {
    this.root = path.resolve(root);
  }

  /**
   * Absolute path for a normalized relative path. Refuses to pass through a
   * symlink, so a link inside an allowed folder cannot lead somewhere else.
   */
  async #abs(rel) {
    let current = this.root;
    for (const part of rel.split("/").filter(Boolean)) {
      current = path.join(current, part);
      let stat;
      try {
        stat = await fs.lstat(current);
      } catch (err) {
        if (err.code === "ENOENT") break;
        throw err;
      }
      if (stat.isSymbolicLink()) throw new VaultError(`"${rel}" goes through a symlink, which is not allowed`);
    }
    return path.join(this.root, rel);
  }

  /** Yields every non-hidden regular file under a folder, as relative paths. */
  async *#walk(relDir) {
    let entries;
    try {
      entries = await fs.readdir(path.join(this.root, relDir), { withFileTypes: true });
    } catch (err) {
      if (err.code === "ENOENT" || err.code === "ENOTDIR") return;
      throw err;
    }
    entries.sort((a, b) => a.name.localeCompare(b.name));
    for (const entry of entries) {
      if (entry.name.startsWith(".")) continue;
      const rel = relDir ? `${relDir}/${entry.name}` : entry.name;
      if (entry.isDirectory()) yield* this.#walk(rel);
      else if (entry.isFile()) yield rel;
    }
  }

  async #readable(grant, folder) {
    const dir = normalizeRel(folder ?? "", { allowRoot: true });
    await this.#abs(dir);
    const files = [];
    for await (const rel of this.#walk(dir)) if (grant.canRead(rel)) files.push(rel);
    return { dir, files };
  }

  async #readText(rel) {
    const abs = await this.#abs(rel);
    let stat;
    try {
      stat = await fs.stat(abs);
    } catch (err) {
      if (err.code === "ENOENT" || err.code === "ENOTDIR") throw new VaultError(`Not found: "${rel}"`);
      throw err;
    }
    if (!stat.isFile()) throw new VaultError(`"${rel}" is a folder, not a file`);
    if (stat.size > MAX_FILE_BYTES) throw new VaultError(`"${rel}" is larger than 5 MB`);
    const buffer = await fs.readFile(abs);
    if (buffer.includes(0)) throw new VaultError(`"${rel}" is a binary file`);
    return buffer.toString("utf8");
  }

  async #exists(rel) {
    try {
      await fs.lstat(await this.#abs(rel));
      return true;
    } catch (err) {
      if (err.code === "ENOENT" || err.code === "ENOTDIR") return false;
      throw err;
    }
  }

  async #writeText(rel, content, flag) {
    if (Buffer.byteLength(content) > MAX_FILE_BYTES) throw new VaultError("Content is larger than 5 MB");
    const abs = await this.#abs(rel);
    await fs.mkdir(path.dirname(abs), { recursive: true });
    await fs.writeFile(abs, content, { flag });
  }

  /** Lists readable files. Non-recursive mode shows subfolders as "name/". */
  async list(grant, folder, recursive) {
    const { dir, files } = await this.#readable(grant, folder);
    if (recursive) return files;
    const prefix = dir ? `${dir}/` : "";
    const entries = new Set();
    for (const file of files) {
      const rest = file.slice(prefix.length);
      const slash = rest.indexOf("/");
      entries.add(prefix + (slash === -1 ? rest : rest.slice(0, slash + 1)));
    }
    return [...entries];
  }

  async read(grant, input) {
    const rel = normalizeRel(input);
    grant.assertRead(rel);
    return this.#readText(rel);
  }

  /** Searches readable text files; returns "path:line: text" matches. */
  async search(grant, query, { folder, regex = false, limit = 50 } = {}) {
    let test;
    if (regex) {
      let re;
      try {
        re = new RegExp(query, "i");
      } catch (err) {
        throw new VaultError(`Invalid regular expression: ${err.message}`);
      }
      test = (line) => re.test(line);
    } else {
      const needle = query.toLowerCase();
      test = (line) => line.toLowerCase().includes(needle);
    }
    const { files } = await this.#readable(grant, folder);
    const matches = [];
    for (const rel of files) {
      if (test(rel)) matches.push(`${rel} (path match)`);
      if (TEXT_EXTENSIONS.has(path.extname(rel).toLowerCase())) {
        let text;
        try {
          text = await this.#readText(rel);
        } catch (err) {
          if (err instanceof VaultError) continue;
          throw err;
        }
        const lines = text.split("\n");
        for (let i = 0; i < lines.length && matches.length < limit; i++) {
          if (test(lines[i])) matches.push(`${rel}:${i + 1}: ${lines[i].trim().slice(0, 300)}`);
        }
      }
      if (matches.length >= limit) return { matches: matches.slice(0, limit), truncated: true };
    }
    return { matches, truncated: false };
  }

  /** Readable notes that link to the given note via [[wikilink]] or [text](link). */
  async backlinks(grant, input) {
    const rel = normalizeRel(input);
    const withoutExt = rel.replace(/\.md$/i, "").toLowerCase();
    const basename = withoutExt.split("/").pop();
    const pointsHere = (rawTarget) => {
      let target = rawTarget;
      try {
        target = decodeURIComponent(rawTarget);
      } catch {}
      target = target.split(/[#|]/)[0].trim().replace(/\.md$/i, "").replace(/^\.?\//, "").toLowerCase();
      return target === withoutExt || target === basename || withoutExt.endsWith(`/${target}`);
    };
    const { files } = await this.#readable(grant, "");
    const sources = [];
    for (const file of files) {
      if (file === rel || !file.toLowerCase().endsWith(".md")) continue;
      let text;
      try {
        text = await this.#readText(file);
      } catch (err) {
        if (err instanceof VaultError) continue;
        throw err;
      }
      const targets = [...text.matchAll(/\[\[([^\]\n]+)\]\]|\]\(([^)\n]+)\)/g)].map((m) => m[1] ?? m[2]);
      if (targets.some(pointsHere)) sources.push(file);
    }
    return sources;
  }

  async write(grant, input, content, overwrite) {
    const rel = normalizeRel(input);
    grant.assertWrite(rel);
    try {
      await this.#writeText(rel, content, overwrite ? "w" : "wx");
    } catch (err) {
      if (err.code === "EEXIST") throw new VaultError(`"${rel}" already exists (pass overwrite: true to replace it)`);
      if (err.code === "EISDIR") throw new VaultError(`"${rel}" is a folder`);
      throw err;
    }
    return rel;
  }

  async append(grant, input, content) {
    const rel = normalizeRel(input);
    grant.assertWrite(rel);
    await this.#writeText(rel, content, "a");
    return rel;
  }

  /** Exact string replacement. Needs read too, since the result reveals content. */
  async edit(grant, input, oldText, newText, replaceAll) {
    const rel = normalizeRel(input);
    grant.assertRead(rel);
    grant.assertWrite(rel);
    const text = await this.#readText(rel);
    const count = text.split(oldText).length - 1;
    if (oldText === "" || count === 0) throw new VaultError(`old_text was not found in "${rel}"`);
    if (count > 1 && !replaceAll) {
      throw new VaultError(`old_text occurs ${count} times in "${rel}"; add context or pass replace_all: true`);
    }
    await this.#writeText(rel, text.replaceAll(oldText, () => newText), "w");
    return count;
  }

  async move(grant, fromInput, toInput) {
    const from = normalizeRel(fromInput);
    const to = normalizeRel(toInput);
    grant.assertRead(from);
    grant.assertWrite(from);
    grant.assertWrite(to);
    const absFrom = await this.#abs(from);
    const stat = await fs.stat(absFrom).catch(() => null);
    if (!stat) throw new VaultError(`Not found: "${from}"`);
    if (!stat.isFile()) throw new VaultError(`"${from}" is a folder; only files can be moved`);
    if (await this.#exists(to)) throw new VaultError(`"${to}" already exists`);
    const absTo = await this.#abs(to);
    await fs.mkdir(path.dirname(absTo), { recursive: true });
    await fs.rename(absFrom, absTo);
  }

  async remove(grant, input) {
    const rel = normalizeRel(input);
    grant.assertWrite(rel);
    try {
      await fs.unlink(await this.#abs(rel));
    } catch (err) {
      if (err.code === "ENOENT" || err.code === "ENOTDIR") throw new VaultError(`Not found: "${rel}"`);
      if (err.code === "EISDIR" || err.code === "EPERM") throw new VaultError(`"${rel}" is a folder; only files can be deleted`);
      throw err;
    }
    return rel;
  }
}
