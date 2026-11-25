use serde_json::{Map, Value};

use crate::acl::{Grant, Result, ToolError};
use crate::note;
use crate::vault::Vault;

/// File types whose contents are searched for text.
const TEXT_EXTENSIONS: [&str; 6] = ["md", "canvas", "base", "txt", "csv", "json"];
const MAX_LINE_CHARS: usize = 300;

/// What to search for. All given filters must match (AND).
#[derive(Default)]
pub struct Query {
    /// Case-insensitive text, matched against file contents and paths.
    pub text: Option<String>,
    /// Frontmatter properties that must match.
    pub properties: Map<String, Value>,
    /// A tag, with or without `#`.
    pub tag: Option<String>,
    /// Only search inside this folder.
    pub folder: Option<String>,
    /// Maximum number of result lines.
    pub limit: usize,
}

pub struct Outcome {
    /// `path:line: text` for text matches, or just `path`.
    pub lines: Vec<String>,
    pub truncated: bool,
}

fn extension(rel: &str) -> String {
    rel.rsplit_once('.')
        .map(|(_, ext)| ext.to_lowercase())
        .unwrap_or_default()
}

/// A scalar as the text a person would type: `"active"`, `3` and `true` all become plain text.
fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_lowercase(),
        other => other.to_string().to_lowercase(),
    }
}

/// Whether a note's property value satisfies the value searched for.
///
/// - `null` only requires the property to exist.
/// - A list in the note matches if any item equals the wanted value.
/// - A wanted list requires all of its items to match.
/// - Scalars compare as text, ignoring case, so `"3"` matches `3`.
fn value_matches(actual: &Value, wanted: &Value) -> bool {
    match wanted {
        Value::Null => true,
        Value::Array(all) => all.iter().all(|item| value_matches(actual, item)),
        _ => match actual {
            Value::Array(items) => items
                .iter()
                .any(|item| scalar_text(item) == scalar_text(wanted)),
            other => scalar_text(other) == scalar_text(wanted),
        },
    }
}

/// Searches the files this key may read. Files outside its read patterns are
/// never opened, so they cannot show up or influence the results.
pub fn search(vault: &Vault, grant: &Grant, query: &Query) -> Result<Outcome> {
    let needle = query
        .text
        .as_deref()
        .map(str::to_lowercase)
        .filter(|text| !text.is_empty());
    let tag = match &query.tag {
        None => None,
        Some(raw) => Some(
            note::normalize_tag(raw)
                .ok_or_else(|| ToolError::User(format!("Invalid tag: \"{raw}\"")))?,
        ),
    };
    let uses_metadata = !query.properties.is_empty() || tag.is_some();
    if needle.is_none() && !uses_metadata {
        return Err(ToolError::user(
            "Give at least one of: text, properties, tag",
        ));
    }

    let mut lines = Vec::new();
    for rel in vault.readable_files(grant, query.folder.as_deref())? {
        let ext = extension(&rel);
        // Properties and tags only exist in Markdown notes.
        if uses_metadata && ext != "md" {
            continue;
        }
        let content = if TEXT_EXTENSIONS.contains(&ext.as_str()) {
            match vault.read_text(&rel) {
                Ok(content) => Some(content),
                // Too large or not text: skip it, like a search in Obsidian would.
                Err(ToolError::User(_)) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        let text = content.as_deref().unwrap_or("");

        if !query.properties.is_empty() {
            let props = note::properties(text);
            let all_match = query.properties.iter().all(|(name, wanted)| {
                note::property(&props, name).is_some_and(|actual| value_matches(actual, wanted))
            });
            if !all_match {
                continue;
            }
        }
        if let Some(tag) = &tag
            && !note::tags(text)
                .iter()
                .any(|note_tag| note::tag_matches(note_tag, tag))
        {
            continue;
        }

        match &needle {
            // No text filter: the file itself is the result.
            None => lines.push(rel),
            Some(needle) => {
                let before = lines.len();
                for (index, line) in text.lines().enumerate() {
                    if line.to_lowercase().contains(needle) {
                        let shown: String = line.trim().chars().take(MAX_LINE_CHARS).collect();
                        lines.push(format!("{rel}:{}: {shown}", index + 1));
                    }
                }
                if lines.len() == before && rel.to_lowercase().contains(needle) {
                    lines.push(format!("{rel} (path match)"));
                }
            }
        }

        if lines.len() > query.limit {
            lines.truncate(query.limit);
            return Ok(Outcome {
                lines,
                truncated: true,
            });
        }
    }
    Ok(Outcome {
        lines,
        truncated: false,
    })
}
