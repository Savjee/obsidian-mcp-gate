import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, before, test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { KeyStore } from "../src/keys.js";
import { createServer } from "../src/server.js";

let tmp, vaultPath, server, url, store;
const tokens = {};
const clients = [];

function seed(rel, content) {
  const abs = path.join(vaultPath, rel);
  fs.mkdirSync(path.dirname(abs), { recursive: true });
  fs.writeFileSync(abs, content);
}

async function connect(token) {
  const client = new Client({ name: "test", version: "0" });
  const headers = token ? { Authorization: `Bearer ${token}` } : {};
  await client.connect(new StreamableHTTPClientTransport(new URL(url), { requestInit: { headers } }));
  clients.push(client);
  return client;
}

async function call(client, name, args = {}) {
  const result = await client.callTool({ name, arguments: args });
  return { text: result.content[0].text, isError: result.isError === true };
}

before(async () => {
  tmp = fs.mkdtempSync(path.join(os.tmpdir(), "obsidian-mcp-"));
  vaultPath = path.join(tmp, "vault");
  seed("Welcome.md", "Hello, see [[Idea]] and [[Private/Diary]].\n");
  seed("Projects/Idea.md", "# Idea\nA secret-free plan.\n");
  seed("Projects/Inbox/todo.md", "- buy milk\n");
  seed("Private/Diary.md", "my secret diary, links to [[Idea]]\n");
  seed(".obsidian/app.json", "{}");
  fs.writeFileSync(path.join(tmp, "outside.md"), "outside the vault");
  fs.symlinkSync(path.join(tmp, "outside.md"), path.join(vaultPath, "Projects/Inbox/link.md"));

  store = new KeyStore(path.join(tmp, "keys.json"));
  tokens.reader = store.add("reader", { read: ["**"] });
  tokens.writer = store.add("writer", { read: ["Projects/**"], write: ["Projects/Inbox/**"] });
  tokens.dropbox = store.add("dropbox", { write: ["Projects/Inbox/**"] });

  server = createServer({ vaultPath, keysFile: store.file, auditFile: path.join(tmp, "audit.log") });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  url = `http://127.0.0.1:${server.address().port}/mcp`;
});

after(async () => {
  await Promise.all(clients.map((c) => c.close()));
  server.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});

test("rejects requests without a valid key", async () => {
  for (const headers of [{}, { Authorization: "Bearer obs_wrong" }]) {
    const res = await fetch(url, { method: "POST", headers, body: "{}" });
    assert.equal(res.status, 401);
  }
  await assert.rejects(connect("obs_wrong"));
});

test("a read-only key sees no write tools and can read everything except hidden files", async () => {
  const client = await connect(tokens.reader);
  const names = (await client.listTools()).tools.map((t) => t.name).sort();
  assert.deepEqual(names, ["get_backlinks", "get_permissions", "list_files", "read_note", "search"]);

  assert.match((await call(client, "read_note", { path: "Private/Diary.md" })).text, /secret diary/);
  const listing = (await call(client, "list_files", { recursive: true })).text;
  assert.match(listing, /Projects\/Inbox\/todo\.md/);
  assert.doesNotMatch(listing, /\.obsidian|link\.md/);
  assert.equal((await call(client, "list_files")).text, "Private/\nProjects/\nWelcome.md");

  const hidden = await call(client, "read_note", { path: ".obsidian/app.json" });
  assert.equal(hidden.isError, true);
  const write = await call(client, "write_note", { path: "x.md", content: "x" });
  assert.equal(write.isError, true);
  assert.equal(fs.existsSync(path.join(vaultPath, "x.md")), false);
});

test("a scoped key cannot read, find or learn about files outside its paths", async () => {
  const client = await connect(tokens.writer);

  const denied = await call(client, "read_note", { path: "Private/Diary.md" });
  assert.equal(denied.isError, true);
  assert.match(denied.text, /Permission denied/);
  // A missing file outside the scope gives the same answer as an existing one.
  assert.match((await call(client, "read_note", { path: "Private/Nope.md" })).text, /Permission denied/);

  assert.equal((await call(client, "search", { query: "secret diary" })).text, "No matches.");
  assert.match((await call(client, "search", { query: "secret-free" })).text, /^Projects\/Idea\.md:2:/);
  assert.doesNotMatch((await call(client, "list_files", { recursive: true })).text, /Private|Welcome/);
  // Welcome.md and Private/Diary.md link to Idea, but neither is readable.
  assert.equal((await call(client, "get_backlinks", { path: "Projects/Idea.md" })).text, "No backlinks found.");
});

test("a scoped key can only write inside its write paths", async () => {
  const client = await connect(tokens.writer);

  assert.equal((await call(client, "write_note", { path: "Projects/Inbox/new.md", content: "one" })).isError, false);
  assert.equal((await call(client, "write_note", { path: "Projects/Inbox/new.md", content: "two" })).isError, true);
  await call(client, "append_note", { path: "Projects/Inbox/new.md", content: "\ntwo" });
  await call(client, "edit_note", { path: "Projects/Inbox/new.md", old_text: "one", new_text: "1" });
  assert.equal(fs.readFileSync(path.join(vaultPath, "Projects/Inbox/new.md"), "utf8"), "1\ntwo");

  for (const [tool, args] of [
    ["write_note", { path: "Projects/Idea.md", content: "x", overwrite: true }],
    ["append_note", { path: "Projects/Idea.md", content: "x" }],
    ["edit_note", { path: "Projects/Idea.md", old_text: "Idea", new_text: "x" }],
    ["delete_note", { path: "Projects/Idea.md" }],
    ["move_note", { from: "Projects/Inbox/new.md", to: "Projects/new.md" }],
    ["move_note", { from: "Projects/Idea.md", to: "Projects/Inbox/Idea.md" }],
    ["write_note", { path: "Projects/Inbox/../../Private/x.md", content: "x" }],
    ["write_note", { path: "Projects/Inbox/.hidden.md", content: "x" }],
    ["write_note", { path: "Projects/Inbox/link.md", content: "x", overwrite: true }],
  ]) {
    const result = await call(client, tool, args);
    assert.equal(result.isError, true, `${tool} ${JSON.stringify(args)} should be refused`);
  }
  assert.equal(fs.readFileSync(path.join(vaultPath, "Projects/Idea.md"), "utf8"), "# Idea\nA secret-free plan.\n");
  assert.equal(fs.readFileSync(path.join(tmp, "outside.md"), "utf8"), "outside the vault");
  assert.equal(fs.existsSync(path.join(vaultPath, "Private/x.md")), false);

  await call(client, "move_note", { from: "Projects/Inbox/new.md", to: "Projects/Inbox/Done/new.md" });
  assert.equal((await call(client, "delete_note", { path: "Projects/Inbox/Done/new.md" })).isError, false);
  assert.equal(fs.existsSync(path.join(vaultPath, "Projects/Inbox/Done/new.md")), false);
});

test("a write-only key can drop files but not read them back", async () => {
  const client = await connect(tokens.dropbox);
  const names = (await client.listTools()).tools.map((t) => t.name);
  assert.equal(names.includes("read_note"), false);
  assert.equal((await call(client, "append_note", { path: "Projects/Inbox/todo.md", content: "- eggs\n" })).isError, false);
  const edit = await call(client, "edit_note", { path: "Projects/Inbox/todo.md", old_text: "milk", new_text: "x" });
  assert.match(edit.text, /Permission denied/);
});

test("revoking a key takes effect immediately and calls are audited", async () => {
  const token = store.add("temp", { read: ["**"] });
  const client = await connect(token);
  assert.equal((await call(client, "get_permissions")).isError, false);
  store.revoke("temp");
  await assert.rejects(client.listTools());

  const log = fs.readFileSync(path.join(tmp, "audit.log"), "utf8");
  assert.match(log, /"key":"writer","tool":"write_note","args":\{"path":"Projects\/Inbox\/new.md"\},"ok":true/);
  assert.match(log, /"event":"auth_failed"/);
  // Note contents and key secrets never end up in the log.
  assert.doesNotMatch(log, /my secret diary|buy milk|obs_/);
});
