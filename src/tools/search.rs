use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{Access, VaultTool};
use crate::acl::{Grant, Result};
use crate::search::{Query, search};
use crate::vault::Vault;

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

pub struct Search;

#[derive(Deserialize, JsonSchema)]
pub struct Args {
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

impl VaultTool for Search {
    const NAME: &'static str = "search";
    const DESCRIPTION: &'static str = "Search notes by text, frontmatter properties and/or tag. \
        All given filters must match. Returns path:line: text for text matches, \
        otherwise one path per line.";
    const ACCESS: Access = Access::Read;
    type Args = Args;

    fn run(vault: &Vault, grant: &Grant, args: Args) -> Result<String> {
        let query = Query {
            text: args.text,
            properties: args.properties.unwrap_or_default(),
            tag: args.tag,
            folder: args.folder,
            limit: args.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT),
        };
        let outcome = search(vault, grant, &query)?;
        if outcome.lines.is_empty() {
            return Ok("No matches.".to_string());
        }
        let mut text = outcome.lines.join("\n");
        if outcome.truncated {
            text.push_str("\n… more matches exist; raise limit or narrow the search.");
        }
        Ok(text)
    }
}
