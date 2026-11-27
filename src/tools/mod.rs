//! The MCP tools, one file per tool.
//!
//! A tool is a type that implements [`VaultTool`]: a name, a description, the
//! access a key needs to be offered the tool, an argument struct and a `run`
//! function. The JSON schema the agent sees is generated from the argument
//! struct; the doc comments on its fields become the parameter descriptions.
//!
//! To add a tool: create a file next to this one, implement [`VaultTool`] in
//! it, and add it to [`registry`].

mod append_note;
mod delete_note;
mod edit_note;
mod get_permissions;
mod list_files;
mod read_note;
mod search;
mod write_note;

use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::acl::{Grant, Result, ToolError};
use crate::vault::Vault;

/// What a key needs before a tool is offered to it at all. A key that lacks
/// it never sees the tool, and calling it anyway gives "Unknown tool".
///
/// This only decides whether the tool is offered. Each tool still checks the
/// specific paths it touches against the key's patterns.
#[derive(Clone, Copy)]
pub enum Access {
    /// Every key gets the tool.
    Always,
    /// The key has at least one read pattern.
    Read,
    /// The key has at least one write pattern.
    Write,
    /// The key has both read and write patterns.
    ReadWrite,
}

impl Access {
    fn allows(self, grant: &Grant) -> bool {
        let read = !grant.read.is_empty();
        let write = !grant.write.is_empty();
        match self {
            Self::Always => true,
            Self::Read => read,
            Self::Write => write,
            Self::ReadWrite => read && write,
        }
    }

    /// Tools that cannot write are marked read-only for the agent.
    fn read_only(self) -> bool {
        matches!(self, Self::Always | Self::Read)
    }
}

/// One MCP tool.
pub trait VaultTool {
    const NAME: &'static str;
    /// Shown to the agent; explains what the tool does and how to use it.
    const DESCRIPTION: &'static str;
    const ACCESS: Access;
    /// The tool's arguments, parsed from the JSON the agent sends.
    type Args: DeserializeOwned + JsonSchema + 'static;

    /// Runs the tool and returns the text shown to the agent.
    fn run(vault: &Vault, grant: &Grant, args: Self::Args) -> Result<String>;
}

/// A tool in the registry. Each tool has its own argument type; these
/// function pointers hide that, so all tools fit in one list.
struct Entry {
    name: &'static str,
    access: Access,
    definition: fn() -> Tool,
    run: fn(&Vault, &Grant, JsonObject) -> Result<String>,
}

fn entry<T: VaultTool>() -> Entry {
    Entry {
        name: T::NAME,
        access: T::ACCESS,
        definition: definition::<T>,
        run: parse_and_run::<T>,
    }
}

fn definition<T: VaultTool>() -> Tool {
    Tool::new(T::NAME, T::DESCRIPTION, JsonObject::new())
        .with_input_schema::<T::Args>()
        .with_annotations(ToolAnnotations::new().read_only(T::ACCESS.read_only()))
}

fn parse_and_run<T: VaultTool>(vault: &Vault, grant: &Grant, args: JsonObject) -> Result<String> {
    let args = serde_json::from_value(Value::Object(args))
        .map_err(|err| ToolError::User(format!("Invalid arguments: {err}")))?;
    T::run(vault, grant, args)
}

/// Every tool, in the order agents see them.
fn registry() -> Vec<Entry> {
    vec![
        entry::<get_permissions::GetPermissions>(),
        entry::<list_files::ListFiles>(),
        entry::<read_note::ReadNote>(),
        entry::<search::Search>(),
        entry::<write_note::WriteNote>(),
        entry::<append_note::AppendNote>(),
        entry::<edit_note::EditNote>(),
        entry::<delete_note::DeleteNote>(),
    ]
}

/// The tools this key is offered.
pub fn available(grant: &Grant) -> Vec<Tool> {
    registry()
        .iter()
        .filter(|entry| entry.access.allows(grant))
        .map(|entry| (entry.definition)())
        .collect()
}

/// Runs a tool and returns the text shown to the agent.
pub fn call(vault: &Vault, grant: &Grant, name: &str, args: JsonObject) -> Result<String> {
    // A tool this key is not offered behaves exactly like a tool that does not exist.
    let entry = registry()
        .into_iter()
        .find(|entry| entry.name == name && entry.access.allows(grant))
        .ok_or_else(|| ToolError::User(format!("Unknown tool: {name}")))?;
    (entry.run)(vault, grant, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_are_unique() {
        let mut names: Vec<_> = registry().iter().map(|entry| entry.name).collect();
        let total = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), total);
    }

    #[test]
    fn tools_are_offered_by_access() {
        let names = |read: &[&str], write: &[&str]| {
            let grant = Grant::new(
                "test".to_string(),
                read.iter().map(|s| s.to_string()).collect(),
                write.iter().map(|s| s.to_string()).collect(),
            )
            .unwrap();
            available(&grant)
                .into_iter()
                .map(|tool| tool.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&["**"], &[]),
            ["get_permissions", "list_files", "read_note", "search"]
        );
        assert_eq!(
            names(&[], &["Inbox/**"]),
            ["get_permissions", "write_note", "append_note"]
        );
        assert_eq!(names(&["**"], &["**"]).len(), 8);
    }
}
