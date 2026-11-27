use schemars::JsonSchema;
use serde::Deserialize;

use super::{Access, VaultTool};
use crate::acl::{Grant, Result, ToolError};
use crate::vault::Vault;

pub struct DeleteNote;

#[derive(Deserialize, JsonSchema)]
pub struct Args {
    /// Exact path of one file, relative to the vault root, e.g. Projects/Old idea.md
    path: String,
}

impl VaultTool for DeleteNote {
    const NAME: &'static str = "delete_note";
    const DESCRIPTION: &'static str = "Delete one file (a note or attachment) by its exact path. \
         No wildcards and no folders. Requires read and write access to it.";
    // Needs read too: a key should not be able to delete what it may not see.
    const ACCESS: Access = Access::ReadWrite;
    type Args = Args;

    fn run(vault: &Vault, grant: &Grant, args: Args) -> Result<String> {
        // Nothing is ever expanded, but say so instead of answering "Not found".
        // Obsidian does not allow these characters in file names anyway.
        if args.path.contains(['*', '?']) {
            return Err(ToolError::user(
                "delete_note takes one exact path; wildcards are not supported",
            ));
        }
        let rel = vault.delete(grant, &args.path)?;
        Ok(format!("Deleted {rel}"))
    }
}
