//! The MCP tools. Each tool has an argument struct; its JSON schema (what the
//! agent sees) is generated from that struct, and the doc comments on the
//! fields become the parameter descriptions.

use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::acl::{Grant, Result, ToolError};
use crate::search::{self, Query};
use crate::vault::Vault;

const LIST_LIMIT: usize = 2000;
const DEFAULT_SEARCH_LIMIT: usize = 50;
const MAX_SEARCH_LIMIT: usize = 200;

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Deserialize, JsonSchema)]
struct ListFilesArgs {
    /// Folder to list; defaults to the vault root.
    folder: Option<String>,
    /// Also list all files in subfolders (default false).
    recursive: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
struct ReadNoteArgs {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
}

#[derive(Deserialize, JsonSchema)]
struct SearchArgs {
    /// Text to find in note contents and paths (case-insensitive).
    text: Option<String>,
    /// Frontmatter properties that must match, e.g. {"status": "active"}.
    /// A list property matches if it contains the value. Use null to only
    /// require that the property exists.
    properties: Option<Map<String, Value>>,
    /// Tag to find, with or without #. Also matches nested tags: "project" finds #project/work.
    tag: Option<String>,
    /// Only search inside this folder.
    folder: Option<String>,
    /// Maximum number of result lines (default 50, maximum 200).
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct WriteNoteArgs {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
    /// Full content of the file.
    content: String,
    /// Replace the file if it already exists (default false).
    overwrite: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
struct AppendNoteArgs {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
    /// Text to append. Include your own leading newline if needed.
    content: String,
}

#[derive(Deserialize, JsonSchema)]
struct EditNoteArgs {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
    /// Exact text to replace. Must occur exactly once unless replace_all is true.
    old_text: String,
    /// Replacement text.
    new_text: String,
    /// Replace every occurrence (default false).
    replace_all: Option<bool>,
}

fn tool<Args: JsonSchema + 'static>(
    name: &'static str,
    description: &'static str,
    read_only: bool,
) -> Tool {
    Tool::new(name, description, JsonObject::new())
        .with_input_schema::<Args>()
        .with_annotations(ToolAnnotations::new().read_only(read_only))
}

/// The tools this key may use. A key without write patterns does not get the
/// write tools at all, so a read-only agent never sees them.
pub fn available(grant: &Grant) -> Vec<Tool> {
    let can_read = !grant.read.is_empty();
    let can_write = !grant.write.is_empty();

    let mut tools = vec![tool::<NoArgs>(
        "get_permissions",
        "Show which vault paths this API key may read and write.",
        true,
    )];
    if can_read {
        tools.push(tool::<ListFilesArgs>(
            "list_files",
            "List files in the vault that this key may read. Folders end with a slash.",
            true,
        ));
        tools.push(tool::<ReadNoteArgs>(
            "read_note",
            "Read the full text of a note or other text file.",
            true,
        ));
        tools.push(tool::<SearchArgs>(
            "search",
            "Search notes by text, frontmatter properties and/or tag. All given filters must match. \
             Returns path:line: text for text matches, otherwise one path per line.",
            true,
        ));
    }
    if can_write {
        tools.push(tool::<WriteNoteArgs>(
            "write_note",
            "Create a note. Fails if it already exists unless overwrite is true.",
            false,
        ));
        tools.push(tool::<AppendNoteArgs>(
            "append_note",
            "Append text to the end of a note, creating it if it does not exist.",
            false,
        ));
    }
    if can_read && can_write {
        tools.push(tool::<EditNoteArgs>(
            "edit_note",
            "Replace an exact piece of text in a note. Requires read and write access to it.",
            false,
        ));
    }
    tools
}

fn parse<Args: DeserializeOwned>(args: JsonObject) -> Result<Args> {
    serde_json::from_value(Value::Object(args))
        .map_err(|err| ToolError::User(format!("Invalid arguments: {err}")))
}

fn patterns(globs: &[String]) -> String {
    if globs.is_empty() {
        "(nothing)".to_string()
    } else {
        globs.join(", ")
    }
}

/// Runs a tool and returns the text shown to the agent.
pub fn call(vault: &Vault, grant: &Grant, name: &str, args: JsonObject) -> Result<String> {
    // A tool this key was not offered behaves exactly like a tool that does not exist.
    if !available(grant).iter().any(|tool| tool.name == name) {
        return Err(ToolError::User(format!("Unknown tool: {name}")));
    }

    match name {
        "get_permissions" => Ok(format!(
            "Key: {}\nRead:  {}\nWrite: {}",
            grant.name,
            patterns(&grant.read),
            patterns(&grant.write)
        )),
        "list_files" => {
            let args: ListFilesArgs = parse(args)?;
            let entries = vault.list(
                grant,
                args.folder.as_deref(),
                args.recursive.unwrap_or(false),
            )?;
            if entries.is_empty() {
                return Ok("No readable files here.".to_string());
            }
            let mut text = entries
                .iter()
                .take(LIST_LIMIT)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            if entries.len() > LIST_LIMIT {
                text.push_str(&format!(
                    "\n… {} more; list a subfolder to narrow down.",
                    entries.len() - LIST_LIMIT
                ));
            }
            Ok(text)
        }
        "read_note" => {
            let args: ReadNoteArgs = parse(args)?;
            vault.read(grant, &args.path)
        }
        "search" => {
            let args: SearchArgs = parse(args)?;
            let query = Query {
                text: args.text,
                properties: args.properties.unwrap_or_default(),
                tag: args.tag,
                folder: args.folder,
                limit: args
                    .limit
                    .unwrap_or(DEFAULT_SEARCH_LIMIT)
                    .clamp(1, MAX_SEARCH_LIMIT),
            };
            let outcome = search::search(vault, grant, &query)?;
            if outcome.lines.is_empty() {
                return Ok("No matches.".to_string());
            }
            let mut text = outcome.lines.join("\n");
            if outcome.truncated {
                text.push_str("\n… more matches exist; raise limit or narrow the search.");
            }
            Ok(text)
        }
        "write_note" => {
            let args: WriteNoteArgs = parse(args)?;
            let rel = vault.write(
                grant,
                &args.path,
                &args.content,
                args.overwrite.unwrap_or(false),
            )?;
            Ok(format!("Wrote {rel}"))
        }
        "append_note" => {
            let args: AppendNoteArgs = parse(args)?;
            let rel = vault.append(grant, &args.path, &args.content)?;
            Ok(format!("Appended to {rel}"))
        }
        "edit_note" => {
            let args: EditNoteArgs = parse(args)?;
            let count = vault.edit(
                grant,
                &args.path,
                &args.old_text,
                &args.new_text,
                args.replace_all.unwrap_or(false),
            )?;
            let plural = if count == 1 { "" } else { "s" };
            Ok(format!(
                "Replaced {count} occurrence{plural} in {}",
                args.path
            ))
        }
        _ => Err(ToolError::User(format!("Unknown tool: {name}"))),
    }
}
