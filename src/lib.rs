//! MCP server for an Obsidian vault with per-key path permissions.
//!
//! The vault is a folder of Markdown files, kept in sync by Obsidian Headless.
//! This server reads and writes those files directly.
//!
//! - [`acl`]: path cleaning and the permissions of one key
//! - [`keys`]: the API key store
//! - [`vault`]: file operations, each checked against a key's permissions
//! - [`note`]: frontmatter and tag parsing
//! - [`search`]: search by text, properties and tags
//! - [`tools`]: the MCP tools, one file per tool in `src/tools/`
//! - [`server`]: HTTP, authentication and the MCP protocol
//! - [`audit`]: the audit log

pub mod acl;
pub mod audit;
pub mod keys;
pub mod note;
pub mod search;
pub mod server;
pub mod tools;
pub mod vault;
