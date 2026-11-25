use schemars::JsonSchema;
use serde::Deserialize;

use super::{Access, VaultTool};
use crate::acl::{Grant, Result};
use crate::vault::Vault;

pub struct WriteNote;

#[derive(Deserialize, JsonSchema)]
pub struct Args {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
    /// Full content of the file.
    content: String,
    /// Replace the file if it already exists (default false).
    overwrite: Option<bool>,
}

impl VaultTool for WriteNote {
    const NAME: &'static str = "write_note";
    const DESCRIPTION: &'static str =
        "Create a note. Fails if it already exists unless overwrite is true.";
    const ACCESS: Access = Access::Write;
    type Args = Args;

    fn run(vault: &Vault, grant: &Grant, args: Args) -> Result<String> {
        let rel = vault.write(
            grant,
            &args.path,
            &args.content,
            args.overwrite.unwrap_or(false),
        )?;
        Ok(format!("Wrote {rel}"))
    }
}
