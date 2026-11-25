use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use obsidian_mcp::audit::Audit;
use obsidian_mcp::keys::KeyStore;
use obsidian_mcp::server::{AppState, router};
use obsidian_mcp::vault::Vault;

/// MCP server for an Obsidian vault with per-key path permissions.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// File that stores the API keys (hashed).
    #[arg(
        long,
        env = "KEYS_FILE",
        default_value = "/config/mcp/keys.json",
        global = true
    )]
    keys_file: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the MCP server.
    Serve {
        /// Folder that holds the vault.
        #[arg(long, env = "VAULT_PATH", default_value = "/vault")]
        vault_path: PathBuf,
        /// Address to listen on.
        #[arg(long, env = "HOST", default_value = "0.0.0.0")]
        host: String,
        #[arg(long, env = "PORT", default_value_t = 3000)]
        port: u16,
        /// File the audit log is appended to.
        #[arg(long, env = "AUDIT_FILE", default_value = "/config/mcp/audit.log")]
        audit_file: PathBuf,
    },
    /// Manage API keys.
    Keys {
        #[command(subcommand)]
        action: KeysAction,
    },
}

#[derive(Subcommand)]
enum KeysAction {
    /// Create a key. Patterns are globs relative to the vault root, e.g. '**' or 'Projects/**'.
    Add {
        name: String,
        /// Paths the key may read (repeatable).
        #[arg(long)]
        read: Vec<String>,
        /// Paths the key may write (repeatable).
        #[arg(long)]
        write: Vec<String>,
    },
    /// Show all keys and their permissions.
    List,
    /// Give a key a new secret, keeping its permissions.
    Rotate { name: String },
    /// Delete a key.
    Revoke { name: String },
}

fn patterns(globs: &[String]) -> String {
    if globs.is_empty() {
        "(nothing)".to_string()
    } else {
        globs.join(", ")
    }
}

fn print_token(token: &str) {
    println!("\n  {token}\n\nStore it now: only its hash is kept, it cannot be shown again.");
}

fn run_keys(store: &KeyStore, action: KeysAction) -> Result<()> {
    match action {
        KeysAction::Add { name, read, write } => {
            let token = store.add(&name, read.clone(), write.clone())?;
            println!("Created key \"{name}\"");
            println!("  read:  {}", patterns(&read));
            println!("  write: {}", patterns(&write));
            print_token(&token);
        }
        KeysAction::List => {
            let keys = store.list()?;
            if keys.is_empty() {
                println!("No keys yet. Create one with: keys add <name> --read '**'");
            }
            for key in keys {
                println!("{}  (created {})", key.name, key.created);
                println!("  read:  {}", patterns(&key.read));
                println!("  write: {}", patterns(&key.write));
            }
        }
        KeysAction::Rotate { name } => {
            let token = store.rotate(&name)?;
            println!("Rotated key \"{name}\". The old secret no longer works.");
            print_token(&token);
        }
        KeysAction::Revoke { name } => {
            store.revoke(&name)?;
            println!("Revoked key \"{name}\"");
        }
    }
    Ok(())
}

/// Resolves when the process is asked to stop (Ctrl-C or `docker stop`).
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate()).expect("can listen for SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let keys = KeyStore::new(cli.keys_file);

    match cli.command {
        Command::Keys { action } => run_keys(&keys, action),
        Command::Serve {
            vault_path,
            host,
            port,
            audit_file,
        } => {
            let audit = Audit::new(Some(&audit_file))
                .with_context(|| format!("opening audit log {}", audit_file.display()))?;
            let state = Arc::new(AppState {
                vault: Vault::new(&vault_path),
                keys,
                audit,
            });

            let listener = tokio::net::TcpListener::bind((host.as_str(), port))
                .await
                .with_context(|| format!("listening on {host}:{port}"))?;
            println!(
                "[mcp] listening on http://{host}:{port}/mcp (vault: {})",
                vault_path.display()
            );
            axum::serve(listener, router(state))
                .with_graceful_shutdown(shutdown_signal())
                .await?;
            Ok(())
        }
    }
}
