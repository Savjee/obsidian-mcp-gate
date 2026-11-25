use schemars::JsonSchema;
use serde::Deserialize;

use super::{Access, VaultTool};
use crate::acl::{Grant, Result};
use crate::vault::Vault;

pub struct EditNote;

#[derive(Deserialize, JsonSchema)]
pub struct Args {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
    /// Exact text to replace. Must occur exactly once unless replace_all is true.
    old_text: String,
    /// Replacement text.
    new_text: String,
    /// Replace every occurrence (default false).
    replace_all: Option<bool>,
}

impl VaultTool for EditNote {
    const NAME: &'static str = "edit_note";
    const DESCRIPTION: &'static str =
        "Replace an exact piece of text in a note. Requires read and write access to it.";
    // Needs read too: whether old_text is found reveals what the note contains.
    const ACCESS: Access = Access::ReadWrite;
    type Args = Args;

    fn run(vault: &Vault, grant: &Grant, args: Args) -> Result<String> {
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
}
