use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::acl::{Grant, Result, ToolError, normalize_rel};

const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;

/// File operations on the vault folder.
///
/// Every public method takes the caller's [`Grant`] and checks it before
/// touching the filesystem, so a denied path reveals nothing about whether
/// the file exists.
pub struct Vault {
    root: PathBuf,
}

impl Vault {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Vault { root: root.into() }
    }

    /// Absolute path for a clean relative path. Refuses to pass through a
    /// symlink, so a link inside an allowed folder cannot lead somewhere else.
    fn abs(&self, rel: &str) -> Result<PathBuf> {
        let mut current = self.root.clone();
        for part in rel.split('/').filter(|part| !part.is_empty()) {
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(ToolError::User(format!(
                        "\"{rel}\" goes through a symlink, which is not allowed"
                    )));
                }
                Ok(_) => {}
                // The rest of the path does not exist yet, so there is nothing more to check.
                Err(err) if err.kind() == ErrorKind::NotFound => break,
                Err(err) => return Err(err.into()),
            }
        }
        Ok(self.root.join(rel))
    }

    /// Every non-hidden regular file under a folder, as sorted relative paths.
    fn walk(&self, rel_dir: &str) -> Vec<String> {
        let is_hidden = |name: &std::ffi::OsStr| name.to_string_lossy().starts_with('.');
        WalkDir::new(self.root.join(rel_dir))
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| entry.depth() == 0 || !is_hidden(entry.file_name()))
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_file())
            .filter_map(|entry| self.rel_path(entry.path()))
            .collect()
    }

    fn rel_path(&self, abs: &Path) -> Option<String> {
        let rel = abs.strip_prefix(&self.root).ok()?;
        let parts: Option<Vec<&str>> = rel.iter().map(|part| part.to_str()).collect();
        Some(parts?.join("/"))
    }

    /// The files under `folder` that this key may read.
    pub fn readable_files(&self, grant: &Grant, folder: Option<&str>) -> Result<Vec<String>> {
        let dir = normalize_rel(folder.unwrap_or(""), true)?;
        self.abs(&dir)?;
        Ok(self
            .walk(&dir)
            .into_iter()
            .filter(|rel| grant.can_read(rel))
            .collect())
    }

    /// Reads a text file. The caller must have checked permissions already.
    pub fn read_text(&self, rel: &str) -> Result<String> {
        let abs = self.abs(rel)?;
        let meta = match fs::metadata(&abs) {
            Ok(meta) => meta,
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Err(ToolError::User(format!("Not found: \"{rel}\"")));
            }
            Err(err) => return Err(err.into()),
        };
        if !meta.is_file() {
            return Err(ToolError::User(format!(
                "\"{rel}\" is a folder, not a file"
            )));
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(ToolError::User(format!("\"{rel}\" is larger than 5 MB")));
        }
        String::from_utf8(fs::read(&abs)?)
            .map_err(|_| ToolError::User(format!("\"{rel}\" is not a text file")))
    }

    fn check_size(content: &str) -> Result<()> {
        if content.len() as u64 > MAX_FILE_BYTES {
            return Err(ToolError::user("Content is larger than 5 MB"));
        }
        Ok(())
    }

    fn create_parent(abs: &Path) -> Result<()> {
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(())
    }

    /// Lists readable files. Non-recursive mode shows subfolders as `name/`.
    pub fn list(
        &self,
        grant: &Grant,
        folder: Option<&str>,
        recursive: bool,
    ) -> Result<Vec<String>> {
        let files = self.readable_files(grant, folder)?;
        if recursive {
            return Ok(files);
        }
        let dir = normalize_rel(folder.unwrap_or(""), true)?;
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut entries: Vec<String> = Vec::new();
        for file in &files {
            let rest = &file[prefix.len()..];
            let entry = match rest.find('/') {
                Some(slash) => format!("{prefix}{}", &rest[..=slash]),
                None => file.clone(),
            };
            if !entries.contains(&entry) {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    pub fn read(&self, grant: &Grant, path: &str) -> Result<String> {
        let rel = normalize_rel(path, false)?;
        grant.assert_read(&rel)?;
        self.read_text(&rel)
    }

    /// Creates a file. An existing file is only replaced if `overwrite` is set.
    pub fn write(
        &self,
        grant: &Grant,
        path: &str,
        content: &str,
        overwrite: bool,
    ) -> Result<String> {
        let rel = normalize_rel(path, false)?;
        grant.assert_write(&rel)?;
        Self::check_size(content)?;
        let abs = self.abs(&rel)?;
        Self::create_parent(&abs)?;

        let mut options = fs::OpenOptions::new();
        options.write(true);
        if overwrite {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }
        let mut file = match options.open(&abs) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                return Err(ToolError::User(format!(
                    "\"{rel}\" already exists (pass overwrite: true to replace it)"
                )));
            }
            Err(err) if err.kind() == ErrorKind::IsADirectory => {
                return Err(ToolError::User(format!("\"{rel}\" is a folder")));
            }
            Err(err) => return Err(err.into()),
        };
        file.write_all(content.as_bytes())?;
        Ok(rel)
    }

    /// Appends to the end of a file, creating it if needed.
    pub fn append(&self, grant: &Grant, path: &str, content: &str) -> Result<String> {
        let rel = normalize_rel(path, false)?;
        grant.assert_write(&rel)?;
        Self::check_size(content)?;
        let abs = self.abs(&rel)?;
        Self::create_parent(&abs)?;
        let mut file = match fs::OpenOptions::new().append(true).create(true).open(&abs) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::IsADirectory => {
                return Err(ToolError::User(format!("\"{rel}\" is a folder")));
            }
            Err(err) => return Err(err.into()),
        };
        file.write_all(content.as_bytes())?;
        Ok(rel)
    }

    /// Replaces an exact piece of text and returns how often it was replaced.
    /// Needs read access too, because the outcome reveals what the file contains.
    pub fn edit(
        &self,
        grant: &Grant,
        path: &str,
        old_text: &str,
        new_text: &str,
        replace_all: bool,
    ) -> Result<usize> {
        let rel = normalize_rel(path, false)?;
        grant.assert_read(&rel)?;
        grant.assert_write(&rel)?;
        let text = self.read_text(&rel)?;
        let count = if old_text.is_empty() {
            0
        } else {
            text.matches(old_text).count()
        };
        if count == 0 {
            return Err(ToolError::User(format!(
                "old_text was not found in \"{rel}\""
            )));
        }
        if count > 1 && !replace_all {
            return Err(ToolError::User(format!(
                "old_text occurs {count} times in \"{rel}\"; add context or pass replace_all: true"
            )));
        }
        let updated = text.replace(old_text, new_text);
        Self::check_size(&updated)?;
        fs::write(self.abs(&rel)?, updated)?;
        Ok(count)
    }

    /// Deletes one regular file. Never a folder, never a symlink, and the
    /// path is taken literally. Needs read access too, like [`Vault::edit`].
    pub fn delete(&self, grant: &Grant, path: &str) -> Result<String> {
        let rel = normalize_rel(path, false)?;
        grant.assert_read(&rel)?;
        grant.assert_write(&rel)?;
        let abs = self.abs(&rel)?;
        match fs::symlink_metadata(&abs) {
            Ok(meta) if meta.is_file() => {}
            Ok(meta) if meta.is_dir() => {
                return Err(ToolError::User(format!(
                    "\"{rel}\" is a folder; only single files can be deleted"
                )));
            }
            Ok(_) => return Err(ToolError::User(format!("\"{rel}\" is not a file"))),
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Err(ToolError::User(format!("Not found: \"{rel}\"")));
            }
            Err(err) => return Err(err.into()),
        }
        fs::remove_file(&abs)?;
        Ok(rel)
    }
}
