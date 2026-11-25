use std::fmt;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// Why a tool call failed.
#[derive(Debug)]
pub enum ToolError {
    /// A problem the calling agent can understand and act on. The message is shown to it.
    User(String),
    /// An unexpected filesystem failure. The agent only sees "Internal error".
    Internal(std::io::Error),
}

pub type Result<T> = std::result::Result<T, ToolError>;

impl ToolError {
    pub fn user(message: impl Into<String>) -> Self {
        ToolError::User(message.into())
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolError::User(message) => write!(f, "{message}"),
            ToolError::Internal(err) => write!(f, "{err}"),
        }
    }
}

impl From<std::io::Error> for ToolError {
    fn from(err: std::io::Error) -> Self {
        ToolError::Internal(err)
    }
}

/// Turns a caller-supplied path into a clean vault-relative path (`a/b/c.md`).
///
/// Rejects anything that could escape the vault or reach hidden folders
/// (`.obsidian`, `.trash`, `.git`, ...), which are never accessible through MCP.
pub fn normalize_rel(input: &str, allow_root: bool) -> Result<String> {
    if input.contains('\0') {
        return Err(ToolError::user("Path contains a NUL byte"));
    }
    let cleaned = input.replace('\\', "/");
    let parts: Vec<&str> = cleaned
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(ToolError::user("Path may not contain \"..\""));
    }
    if parts.iter().any(|part| part.starts_with('.')) {
        return Err(ToolError::user(
            "Hidden (dot-prefixed) files and folders are not accessible",
        ));
    }
    if parts.is_empty() && !allow_root {
        return Err(ToolError::user("Path is required"));
    }
    Ok(parts.join("/"))
}

/// Compiles glob patterns such as `**`, `Projects/**` or `Journal/2026-*.md`.
/// `*` stays within one path segment; `**` crosses folders.
pub fn compile_globs(patterns: &[String]) -> std::result::Result<GlobSet, globset::Error> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        builder.add(GlobBuilder::new(pattern).literal_separator(true).build()?);
    }
    builder.build()
}

/// Glob patterns as one readable line, for showing a key's permissions.
pub fn describe_globs(globs: &[String]) -> String {
    if globs.is_empty() {
        "(nothing)".to_string()
    } else {
        globs.join(", ")
    }
}

/// The permissions of one API key. Deny by default; read and write are independent.
pub struct Grant {
    pub name: String,
    pub read: Vec<String>,
    pub write: Vec<String>,
    read_set: GlobSet,
    write_set: GlobSet,
}

impl Grant {
    pub fn new(
        name: String,
        read: Vec<String>,
        write: Vec<String>,
    ) -> std::result::Result<Self, globset::Error> {
        let read_set = compile_globs(&read)?;
        let write_set = compile_globs(&write)?;
        Ok(Grant {
            name,
            read,
            write,
            read_set,
            write_set,
        })
    }

    pub fn can_read(&self, rel: &str) -> bool {
        self.read_set.is_match(rel)
    }

    pub fn can_write(&self, rel: &str) -> bool {
        self.write_set.is_match(rel)
    }

    pub fn assert_read(&self, rel: &str) -> Result<()> {
        if self.can_read(rel) {
            Ok(())
        } else {
            Err(ToolError::User(format!(
                "Permission denied: key \"{}\" may not read \"{rel}\"",
                self.name
            )))
        }
    }

    pub fn assert_write(&self, rel: &str) -> Result<()> {
        if self.can_write(rel) {
            Ok(())
        } else {
            Err(ToolError::User(format!(
                "Permission denied: key \"{}\" may not write \"{rel}\"",
                self.name
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(read: &[&str], write: &[&str]) -> Grant {
        let owned = |globs: &[&str]| globs.iter().map(|g| g.to_string()).collect();
        Grant::new("test".into(), owned(read), owned(write)).unwrap()
    }

    #[test]
    fn normalizes_paths() {
        assert_eq!(
            normalize_rel("/Projects//Idea.md", false).unwrap(),
            "Projects/Idea.md"
        );
        assert_eq!(normalize_rel("./a\\b.md", false).unwrap(), "a/b.md");
        assert_eq!(normalize_rel("", true).unwrap(), "");
        assert!(normalize_rel("", false).is_err());
        assert!(normalize_rel("a/../b.md", false).is_err());
        assert!(normalize_rel(".obsidian/app.json", false).is_err());
        assert!(normalize_rel("a/.hidden.md", false).is_err());
    }

    #[test]
    fn globs_follow_folder_boundaries() {
        let g = grant(
            &["Projects/**", "Journal/2026-*.md"],
            &["Projects/Inbox/**"],
        );
        assert!(g.can_read("Projects/Idea.md"));
        assert!(g.can_read("Projects/Inbox/deep/todo.md"));
        assert!(g.can_read("Journal/2026-01-01.md"));
        assert!(!g.can_read("Journal/2026-01/secret.md"));
        assert!(!g.can_read("Private/Diary.md"));
        assert!(g.can_write("Projects/Inbox/todo.md"));
        assert!(!g.can_write("Projects/Idea.md"));
    }

    #[test]
    fn nothing_is_allowed_without_patterns() {
        let g = grant(&[], &[]);
        assert!(!g.can_read("a.md"));
        assert!(!g.can_write("a.md"));
        assert!(grant(&["**"], &[]).can_read("any/where/at/all.md"));
    }
}
