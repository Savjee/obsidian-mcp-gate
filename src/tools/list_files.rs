use schemars::JsonSchema;
use serde::Deserialize;

use super::{Access, VaultTool};
use crate::acl::{Grant, Result};
use crate::vault::Vault;

/// More entries than this are cut off, with a hint to list a subfolder.
const LIMIT: usize = 2000;

pub struct ListFiles;

#[derive(Deserialize, JsonSchema)]
pub struct Args {
    /// Folder to list; defaults to the vault root.
    folder: Option<String>,
    /// Also list all files in subfolders (default false).
    recursive: Option<bool>,
}

impl VaultTool for ListFiles {
    const NAME: &'static str = "list_files";
    const DESCRIPTION: &'static str =
        "List files in the vault that this key may read. Folders end with a slash.";
    const ACCESS: Access = Access::Read;
    type Args = Args;

    fn run(vault: &Vault, grant: &Grant, args: Args) -> Result<String> {
        let entries = vault.list(
            grant,
            args.folder.as_deref(),
            args.recursive.unwrap_or(false),
        )?;
        if entries.is_empty() {
            return Ok("No readable files here.".to_string());
        }
        let mut text = entries[..entries.len().min(LIMIT)].join("\n");
        if entries.len() > LIMIT {
            text.push_str(&format!(
                "\n… {} more; list a subfolder to narrow down.",
                entries.len() - LIMIT
            ));
        }
        Ok(text)
    }
}
