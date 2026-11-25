use schemars::JsonSchema;
use serde::Deserialize;

use super::{Access, VaultTool};
use crate::acl::{Grant, Result};
use crate::vault::Vault;

pub struct AppendNote;

#[derive(Deserialize, JsonSchema)]
pub struct Args {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
    /// Text to append. Include your own leading newline if needed.
    content: String,
}

impl VaultTool for AppendNote {
    const NAME: &'static str = "append_note";
    const DESCRIPTION: &'static str =
        "Append text to the end of a note, creating it if it does not exist.";
    const ACCESS: Access = Access::Write;
    type Args = Args;

    fn run(vault: &Vault, grant: &Grant, args: Args) -> Result<String> {
        let rel = vault.append(grant, &args.path, &args.content)?;
        Ok(format!("Appended to {rel}"))
    }
}
