use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

use serde_json::{Value, json};

/// Writes one JSON line per event to stdout and, if configured, to a file.
/// Entries hold the key name, tool and paths, never note contents or secrets.
pub struct Audit {
    file: Option<Mutex<File>>,
}

impl Audit {
    pub fn new(path: Option<&Path>) -> std::io::Result<Self> {
        let file = match path {
            None => None,
            Some(path) => {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)?;
                }
                let file = fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .mode(0o600)
                    .open(path)?;
                Some(Mutex::new(file))
            }
        };
        Ok(Audit { file })
    }

    /// Logs an event. `entry` must be a JSON object; a timestamp is added.
    pub fn log(&self, entry: Value) {
        let mut line = json!({
            "ts": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        });
        if let (Some(line), Value::Object(fields)) = (line.as_object_mut(), entry) {
            line.extend(fields);
        }
        println!("[audit] {line}");
        if let Some(file) = &self.file
            && let Ok(mut file) = file.lock()
        {
            let _ = writeln!(file, "{line}");
        }
    }
}
