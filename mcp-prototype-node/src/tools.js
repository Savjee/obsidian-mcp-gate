import { z } from "zod";
import { VaultError } from "./acl.js";

const LIST_LIMIT = 2000;

/**
 * Registers the tools this key is allowed to use. Tools that need write access
 * are not registered at all for a key without write patterns, so a read-only
 * agent never sees them.
 */
export function registerTools(server, grant, vault, audit) {
  const canWriteAnything = grant.write.length > 0;
  const canReadAnything = grant.read.length > 0;

  function tool(name, description, inputSchema, { readOnly }, handler) {
    server.registerTool(
      name,
      { description, inputSchema, annotations: { readOnlyHint: readOnly } },
      async (args) => {
        const { content, old_text, new_text, ...logged } = args;
        try {
          const text = await handler(args);
          audit({ key: grant.name, tool: name, args: logged, ok: true });
          return { content: [{ type: "text", text }] };
        } catch (err) {
          const expected = err instanceof VaultError;
          audit({ key: grant.name, tool: name, args: logged, ok: false, error: err.message });
          if (!expected) console.error(`[mcp] ${name} failed:`, err);
          return { isError: true, content: [{ type: "text", text: expected ? err.message : "Internal error" }] };
        }
      },
    );
  }

  const path = z.string().describe("Path relative to the vault root, e.g. Projects/Idea.md");

  tool(
    "get_permissions",
    "Show which vault paths this API key may read and write.",
    {},
    { readOnly: true },
    async () =>
      `Key: ${grant.name}\nRead:  ${grant.read.join(", ") || "(nothing)"}\nWrite: ${grant.write.join(", ") || "(nothing)"}`,
  );

  if (canReadAnything) {
    tool(
      "list_files",
      "List files in the vault that this key may read. Folders end with a slash.",
      {
        folder: z.string().optional().describe("Folder to list; defaults to the vault root"),
        recursive: z.boolean().optional().describe("List all files in subfolders too (default false)"),
      },
      { readOnly: true },
      async ({ folder, recursive }) => {
        const entries = await vault.list(grant, folder, recursive ?? false);
        if (entries.length === 0) return "No readable files here.";
        const shown = entries.slice(0, LIST_LIMIT).join("\n");
        return entries.length > LIST_LIMIT
          ? `${shown}\n… ${entries.length - LIST_LIMIT} more; list a subfolder to narrow down.`
          : shown;
      },
    );

    tool("read_note", "Read the full text of a note or other text file.", { path }, { readOnly: true }, ({ path }) =>
      vault.read(grant, path),
    );

    tool(
      "search",
      "Search file contents and paths (case-insensitive). Returns path:line: text for each match.",
      {
        query: z.string().min(1).describe("Text to find, or a regular expression if regex is true"),
        folder: z.string().optional().describe("Only search inside this folder"),
        regex: z.boolean().optional().describe("Treat query as a regular expression (default false)"),
        limit: z.number().int().min(1).max(200).optional().describe("Maximum matches (default 50)"),
      },
      { readOnly: true },
      async ({ query, ...options }) => {
        const { matches, truncated } = await vault.search(grant, query, options);
        if (matches.length === 0) return "No matches.";
        return matches.join("\n") + (truncated ? "\n… more matches exist; raise limit or narrow the search." : "");
      },
    );

    tool(
      "get_backlinks",
      "List the readable notes that link to a note.",
      { path },
      { readOnly: true },
      async ({ path }) => (await vault.backlinks(grant, path)).join("\n") || "No backlinks found.",
    );
  }

  if (!canWriteAnything) return;

  tool(
    "write_note",
    "Create a file. Fails if it already exists unless overwrite is true.",
    {
      path,
      content: z.string().describe("Full content of the file"),
      overwrite: z.boolean().optional().describe("Replace the file if it exists (default false)"),
    },
    { readOnly: false },
    async ({ path, content, overwrite }) => `Wrote ${await vault.write(grant, path, content, overwrite ?? false)}`,
  );

  tool(
    "append_note",
    "Append text to the end of a file, creating it if needed. Include your own leading newline.",
    { path, content: z.string().describe("Text to append") },
    { readOnly: false },
    async ({ path, content }) => `Appended to ${await vault.append(grant, path, content)}`,
  );

  tool(
    "edit_note",
    "Replace an exact piece of text in a file. Requires read and write access to it.",
    {
      path,
      old_text: z.string().min(1).describe("Exact text to replace; must be unique unless replace_all is true"),
      new_text: z.string().describe("Replacement text"),
      replace_all: z.boolean().optional().describe("Replace every occurrence (default false)"),
    },
    { readOnly: false },
    async ({ path, old_text, new_text, replace_all }) => {
      const count = await vault.edit(grant, path, old_text, new_text, replace_all ?? false);
      return `Replaced ${count} occurrence${count === 1 ? "" : "s"} in ${path}`;
    },
  );

  tool(
    "move_note",
    "Move or rename a file. Links in other notes that point to it are NOT updated.",
    { from: path, to: z.string().describe("New path relative to the vault root") },
    { readOnly: false },
    async ({ from, to }) => {
      await vault.move(grant, from, to);
      return `Moved ${from} to ${to}`;
    },
  );

  tool("delete_note", "Permanently delete a file.", { path }, { readOnly: false }, async ({ path }) =>
    `Deleted ${await vault.remove(grant, path)}`,
  );
}
