use schemars::JsonSchema;
use serde::Deserialize;

use super::{Access, VaultTool};
use crate::acl::{Grant, Result};
use crate::vault::Vault;

pub struct ReadNote;

#[derive(Deserialize, JsonSchema)]
pub struct Args {
    /// Path relative to the vault root, e.g. Projects/Idea.md
    path: String,
}

impl VaultTool for ReadNote {
    const NAME: &'static str = "read_note";
    const DESCRIPTION: &'static str = "Read the full text of a note or other text file.";
    const ACCESS: Access = Access::Read;
    type Args = Args;

    fn run(vault: &Vault, grant: &Grant, args: Args) -> Result<String> {
        vault.read(grant, &args.path)
    }
}
