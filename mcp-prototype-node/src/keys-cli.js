#!/usr/bin/env node
import { parseArgs } from "node:util";
import { config } from "./config.js";
import { KeyStore } from "./keys.js";

const USAGE = `Usage:
  keys add <name> [--read <glob>]... [--write <glob>]...
  keys list
  keys rotate <name>
  keys revoke <name>

Patterns are globs relative to the vault root. Read and write are independent:
a key needs --read to see a file and --write to change it.

Examples:
  keys add reader --read '**'
  keys add inbox-writer --read 'Projects/**' --write 'Projects/Inbox/**'
`;

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    read: { type: "string", multiple: true, default: [] },
    write: { type: "string", multiple: true, default: [] },
    help: { type: "boolean", short: "h" },
  },
});

const [command, name] = positionals;
const store = new KeyStore(config.keysFile);

function printToken(token) {
  console.log(`\n  ${token}\n\nStore it now: only its hash is kept, it cannot be shown again.`);
}

try {
  if (values.help || !command) {
    console.log(USAGE);
  } else if (command === "add" && name) {
    const token = store.add(name, { read: values.read, write: values.write });
    console.log(`Created key "${name}"`);
    console.log(`  read:  ${values.read.join(", ") || "(nothing)"}`);
    console.log(`  write: ${values.write.join(", ") || "(nothing)"}`);
    printToken(token);
  } else if (command === "list") {
    const keys = store.list();
    if (keys.length === 0) console.log("No keys yet. Create one with: keys add <name> --read '**'");
    for (const k of keys) {
      console.log(`${k.name}  (created ${k.created})`);
      console.log(`  read:  ${k.read.join(", ") || "(nothing)"}`);
      console.log(`  write: ${k.write.join(", ") || "(nothing)"}`);
    }
  } else if (command === "rotate" && name) {
    const token = store.rotate(name);
    console.log(`Rotated key "${name}". The old secret no longer works.`);
    printToken(token);
  } else if (command === "revoke" && name) {
    store.revoke(name);
    console.log(`Revoked key "${name}"`);
  } else {
    console.error(USAGE);
    process.exitCode = 2;
  }
} catch (err) {
  console.error(`Error: ${err.message}`);
  process.exitCode = 1;
}
