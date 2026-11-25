use schemars::JsonSchema;
use serde::Deserialize;

use super::{Access, VaultTool};
use crate::acl::{Grant, Result, describe_globs};
use crate::vault::Vault;

pub struct GetPermissions;

#[derive(Deserialize, JsonSchema)]
pub struct Args {}

impl VaultTool for GetPermissions {
    const NAME: &'static str = "get_permissions";
    const DESCRIPTION: &'static str = "Show which vault paths this API key may read and write.";
    const ACCESS: Access = Access::Always;
    type Args = Args;

    fn run(_vault: &Vault, grant: &Grant, _args: Args) -> Result<String> {
        Ok(format!(
            "Key: {}\nRead:  {}\nWrite: {}",
            grant.name,
            describe_globs(&grant.read),
            describe_globs(&grant.write)
        ))
    }
}
