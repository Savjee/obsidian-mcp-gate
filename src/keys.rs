use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::acl::compile_globs;

/// One API key as stored on disk. Only the SHA-256 of the secret is kept.
#[derive(Clone, Serialize, Deserialize)]
pub struct KeyEntry {
    pub name: String,
    pub hash: String,
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub created: String,
}

#[derive(Default, Serialize, Deserialize)]
struct KeyFile {
    keys: Vec<KeyEntry>,
}

/// The key store: a small JSON file. It is read on every request, so keys
/// added or revoked with the CLI apply immediately, without a restart.
pub struct KeyStore {
    file: PathBuf,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Keys are 256-bit random values, so a plain (unsalted, fast) hash is enough.
fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn new_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|err| anyhow::anyhow!("no random source: {err}"))?;
    Ok(format!("obs_{}", hex(&bytes)))
}

/// Compares two strings without stopping at the first difference.
fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |diff, (x, y)| diff | (x ^ y))
            == 0
}

impl KeyStore {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        KeyStore { file: file.into() }
    }

    pub fn list(&self) -> Result<Vec<KeyEntry>> {
        let text = match fs::read_to_string(&self.file) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err).context(format!("reading {}", self.file.display())),
        };
        let parsed: KeyFile =
            serde_json::from_str(&text).context(format!("parsing {}", self.file.display()))?;
        Ok(parsed.keys)
    }

    /// Returns the key entry matching a bearer token, if any.
    pub fn find(&self, token: &str) -> Option<KeyEntry> {
        let wanted = hash(token);
        let keys = match self.list() {
            Ok(keys) => keys,
            Err(err) => {
                eprintln!("[mcp] cannot read keys: {err:#}");
                return None;
            }
        };
        keys.into_iter()
            .find(|key| constant_time_eq(&key.hash, &wanted))
    }

    fn save(&self, keys: Vec<KeyEntry>) -> Result<()> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        // Write to a temporary file first, so a crash cannot leave a half-written key file.
        let tmp = self.file.with_extension("json.tmp");
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        out.write_all(serde_json::to_string_pretty(&KeyFile { keys })?.as_bytes())?;
        out.write_all(b"\n")?;
        fs::rename(&tmp, &self.file)?;
        Ok(())
    }

    /// Creates a key and returns the secret. It is shown once and never stored.
    pub fn add(&self, name: &str, read: Vec<String>, write: Vec<String>) -> Result<String> {
        let valid_name = !name.is_empty()
            && name.len() <= 64
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid_name {
            bail!("Name must be 1-64 characters: letters, digits, _ or -");
        }
        let mut keys = self.list()?;
        if keys.iter().any(|key| key.name == name) {
            bail!("Key \"{name}\" already exists");
        }
        if read.is_empty() && write.is_empty() {
            bail!("Give the key at least one --read or --write pattern");
        }
        compile_globs(&read).context("invalid --read pattern")?;
        compile_globs(&write).context("invalid --write pattern")?;

        let token = new_token()?;
        keys.push(KeyEntry {
            name: name.to_string(),
            hash: hash(&token),
            read,
            write,
            created: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        });
        self.save(keys)?;
        Ok(token)
    }

    /// Replaces the secret of an existing key, keeping its permissions.
    pub fn rotate(&self, name: &str) -> Result<String> {
        let mut keys = self.list()?;
        let Some(key) = keys.iter_mut().find(|key| key.name == name) else {
            bail!("No key named \"{name}\"");
        };
        let token = new_token()?;
        key.hash = hash(&token);
        self.save(keys)?;
        Ok(token)
    }

    pub fn revoke(&self, name: &str) -> Result<()> {
        let mut keys = self.list()?;
        let before = keys.len();
        keys.retain(|key| key.name != name);
        if keys.len() == before {
            bail!("No key named \"{name}\"");
        }
        self.save(keys)
    }
}
