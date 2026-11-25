//! Parsing of the two things Obsidian adds on top of plain Markdown:
//! the YAML frontmatter block ("properties") and tags.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

/// Splits a note into its frontmatter YAML (without the `---` lines) and its body.
/// A note has frontmatter only if its very first line is `---`.
pub fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (None, text);
    };
    if first.trim_end() != "---" {
        return (None, text);
    }
    let mut offset = first.len();
    for line in lines {
        if line.trim_end() == "---" {
            return (
                Some(&text[first.len()..offset]),
                &text[offset + line.len()..],
            );
        }
        offset += line.len();
    }
    (None, text)
}

/// The note's properties. Empty if there is no frontmatter or it is not valid YAML.
pub fn properties(text: &str) -> Map<String, Value> {
    let (Some(yaml), _) = split_frontmatter(text) else {
        return Map::new();
    };
    match yaml_serde::from_str::<Value>(yaml) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// Looks up a property by name, ignoring case like Obsidian does.
pub fn property<'a>(properties: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    properties
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

/// `#tag` in running text: at the start of a line or after whitespace.
static INLINE_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#([\p{L}\p{N}_/-]+)").expect("valid regex"));

/// Lowercase, without `#` or a trailing slash. A tag needs at least one non-digit.
fn clean_tag(raw: &str) -> Option<String> {
    let tag = raw
        .trim()
        .trim_start_matches('#')
        .trim_end_matches('/')
        .to_lowercase();
    if tag.is_empty() || tag.chars().all(|c| c.is_numeric()) {
        None
    } else {
        Some(tag)
    }
}

/// All tags of a note: the `tags` property plus `#tags` in the body
/// (outside fenced code blocks). Nested tags keep their full path: `project/work`.
pub fn tags(text: &str) -> Vec<String> {
    let mut found = Vec::new();

    let props = properties(text);
    for name in ["tags", "tag"] {
        match property(&props, name) {
            Some(Value::Array(items)) => {
                found.extend(items.iter().filter_map(Value::as_str).filter_map(clean_tag));
            }
            Some(Value::String(list)) => {
                found.extend(list.split([',', ' ']).filter_map(clean_tag));
            }
            _ => {}
        }
    }

    let (_, body) = split_frontmatter(text);
    let mut in_code_block = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code_block = !in_code_block;
            continue;
        }
        if in_code_block {
            continue;
        }
        for capture in INLINE_TAG.captures_iter(line) {
            found.extend(clean_tag(&capture[1]));
        }
    }

    found.sort();
    found.dedup();
    found
}

/// Whether a note's tag matches the tag searched for. Like in Obsidian,
/// searching for `project` also finds the nested tag `project/work`.
pub fn tag_matches(note_tag: &str, wanted: &str) -> bool {
    note_tag == wanted
        || (note_tag.starts_with(wanted) && note_tag[wanted.len()..].starts_with('/'))
}

/// Normalizes a tag given by a caller (`#Idea` becomes `idea`).
pub fn normalize_tag(raw: &str) -> Option<String> {
    clean_tag(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOTE: &str = "---\nstatus: active\ntags: [Idea, project/work]\ncount: 3\n---\n# Title\nBody with #Inline and #2026 and a#nottag.\n```\n#incode\n```\nLast #project/home/\n";

    #[test]
    fn splits_frontmatter_from_body() {
        let (yaml, body) = split_frontmatter(NOTE);
        assert_eq!(
            yaml,
            Some("status: active\ntags: [Idea, project/work]\ncount: 3\n")
        );
        assert!(body.starts_with("# Title\n"));
        assert_eq!(
            split_frontmatter("no frontmatter\n---\n"),
            (None, "no frontmatter\n---\n")
        );
        assert_eq!(split_frontmatter("---\nnever closed\n").0, None);
    }

    #[test]
    fn reads_properties() {
        let props = properties(NOTE);
        assert_eq!(property(&props, "Status"), Some(&json!("active")));
        assert_eq!(property(&props, "count"), Some(&json!(3)));
        assert!(properties("---\n: : not yaml [\n---\n").is_empty());
    }

    #[test]
    fn finds_frontmatter_and_inline_tags() {
        assert_eq!(
            tags(NOTE),
            ["idea", "inline", "project/home", "project/work"]
        );
        assert_eq!(tags("---\ntags: one, two\n---\n"), ["one", "two"]);
    }

    #[test]
    fn nested_tags_match_their_parent() {
        assert!(tag_matches("project/work", "project"));
        assert!(tag_matches("project", "project"));
        assert!(!tag_matches("projects", "project"));
        assert!(!tag_matches("project", "project/work"));
    }
}
