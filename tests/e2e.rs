//! End-to-end tests: a real server on a random port, a temporary vault, and
//! MCP requests over HTTP exactly as an agent would send them.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use obsidian_mcp::audit::Audit;
use obsidian_mcp::keys::KeyStore;
use obsidian_mcp::server::{AppState, router};
use obsidian_mcp::vault::Vault;
use serde_json::{Value, json};
use tempfile::TempDir;

struct TestServer {
    dir: TempDir,
    url: String,
    http: reqwest::Client,
    reader: String,
    writer: String,
    dropbox: String,
}

impl TestServer {
    fn vault_path(&self) -> PathBuf {
        self.dir.path().join("vault")
    }

    fn keys(&self) -> KeyStore {
        KeyStore::new(self.dir.path().join("keys.json"))
    }

    fn file(&self, rel: &str) -> String {
        fs::read_to_string(self.vault_path().join(rel)).unwrap()
    }

    fn exists(&self, rel: &str) -> bool {
        self.vault_path().join(rel).exists()
    }

    async fn post(&self, token: &str, body: Value) -> reqwest::Response {
        self.http
            .post(&self.url)
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json, text/event-stream")
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn rpc(&self, token: &str, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let response = self.post(token, body).await;
        assert!(
            response.status().is_success(),
            "{method} gave HTTP {}",
            response.status()
        );
        let reply: Value = response.json().await.unwrap();
        assert!(reply.get("error").is_none(), "{method} failed: {reply}");
        reply["result"].clone()
    }

    async fn tool_names(&self, token: &str) -> Vec<String> {
        let result = self.rpc(token, "tools/list", json!({})).await;
        let mut names: Vec<String> = result["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    /// Calls a tool and returns its text and whether it reported an error.
    async fn call(&self, token: &str, name: &str, args: Value) -> (String, bool) {
        let result = self
            .rpc(
                token,
                "tools/call",
                json!({ "name": name, "arguments": args }),
            )
            .await;
        let text = result["content"][0]["text"].as_str().unwrap().to_string();
        (text, result["isError"].as_bool().unwrap_or(false))
    }

    async fn ok(&self, token: &str, name: &str, args: Value) -> String {
        let (text, is_error) = self.call(token, name, args).await;
        assert!(!is_error, "{name} failed: {text}");
        text
    }

    async fn refused(&self, token: &str, name: &str, args: Value) -> String {
        let (text, is_error) = self.call(token, name, args.clone()).await;
        assert!(
            is_error,
            "{name} {args} should have been refused, got: {text}"
        );
        text
    }
}

fn seed(vault: &Path, rel: &str, content: &str) {
    let path = vault.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

async fn start() -> TestServer {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");

    seed(
        &vault,
        "Welcome.md",
        "Hello, see [[Idea]] and [[Private/Diary]].\n",
    );
    seed(
        &vault,
        "Projects/Idea.md",
        "---\nstatus: active\ntags: [idea, project/work]\npriority: 2\n---\n# Idea\nA secret-free plan.\n",
    );
    seed(
        &vault,
        "Projects/Done.md",
        "---\nstatus: done\n---\nFinished plan. #idea\n",
    );
    seed(&vault, "Projects/Inbox/todo.md", "- buy milk\n");
    seed(
        &vault,
        "Private/Diary.md",
        "---\nstatus: active\ntags: idea\n---\nmy secret diary\n",
    );
    seed(&vault, ".obsidian/app.json", "{}");
    fs::write(dir.path().join("outside.md"), "outside the vault").unwrap();
    std::os::unix::fs::symlink(
        dir.path().join("outside.md"),
        vault.join("Projects/Inbox/link.md"),
    )
    .unwrap();

    let keys = KeyStore::new(dir.path().join("keys.json"));
    let globs = |patterns: &[&str]| patterns.iter().map(|p| p.to_string()).collect::<Vec<_>>();
    let reader = keys.add("reader", globs(&["**"]), vec![]).unwrap();
    let writer = keys
        .add(
            "writer",
            globs(&["Projects/**"]),
            globs(&["Projects/Inbox/**"]),
        )
        .unwrap();
    let dropbox = keys
        .add("dropbox", vec![], globs(&["Projects/Inbox/**"]))
        .unwrap();

    let audit = Audit::new(Some(&dir.path().join("audit.log"))).unwrap();
    let state = Arc::new(AppState {
        vault: Vault::new(&vault),
        keys,
        audit,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });

    TestServer {
        dir,
        url,
        http: reqwest::Client::new(),
        reader,
        writer,
        dropbox,
    }
}

#[tokio::test]
async fn rejects_requests_without_a_valid_key() {
    let server = start().await;
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });

    assert_eq!(server.post("obs_wrong", body.clone()).await.status(), 401);
    let no_header = server
        .http
        .post(&server.url)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(no_header.status(), 401);

    let health = server
        .http
        .get(server.url.replace("/mcp", "/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
}

#[tokio::test]
async fn answers_the_mcp_handshake() {
    let server = start().await;
    let result = server
        .rpc(
            &server.reader,
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "0" }
            }),
        )
        .await;
    assert_eq!(result["serverInfo"]["name"], "obsidian-vault");
    assert!(result["capabilities"]["tools"].is_object());
}

#[tokio::test]
async fn read_only_key_sees_no_write_tools_and_reads_everything_but_hidden_files() {
    let server = start().await;
    let key = &server.reader;

    assert_eq!(
        server.tool_names(key).await,
        ["get_permissions", "list_files", "read_note", "search"]
    );
    assert!(
        server
            .ok(key, "read_note", json!({ "path": "Private/Diary.md" }))
            .await
            .contains("secret diary")
    );

    let all = server
        .ok(key, "list_files", json!({ "recursive": true }))
        .await;
    assert!(all.contains("Projects/Inbox/todo.md"));
    assert!(!all.contains(".obsidian") && !all.contains("link.md"));
    assert_eq!(
        server.ok(key, "list_files", json!({})).await,
        "Private/\nProjects/\nWelcome.md"
    );
    assert_eq!(
        server
            .ok(key, "list_files", json!({ "folder": "Projects" }))
            .await,
        "Projects/Done.md\nProjects/Idea.md\nProjects/Inbox/"
    );

    server
        .refused(key, "read_note", json!({ "path": ".obsidian/app.json" }))
        .await;
    let text = server
        .refused(key, "write_note", json!({ "path": "x.md", "content": "x" }))
        .await;
    assert_eq!(text, "Unknown tool: write_note");
    assert!(!server.exists("x.md"));
}

#[tokio::test]
async fn search_combines_text_properties_and_tags() {
    let server = start().await;
    let key = &server.reader;
    let search = |args: Value| server.ok(key, "search", args);

    // Text: content lines, then paths.
    assert_eq!(
        search(json!({ "text": "SECRET-free" })).await,
        "Projects/Idea.md:7: A secret-free plan."
    );
    assert_eq!(
        search(json!({ "text": "todo" })).await,
        "Projects/Inbox/todo.md (path match)"
    );

    // Properties: scalars, numbers as text, case-insensitive names, "exists".
    assert_eq!(
        search(json!({ "properties": { "status": "active" } })).await,
        "Private/Diary.md\nProjects/Idea.md"
    );
    assert_eq!(
        search(json!({ "properties": { "Priority": "2" } })).await,
        "Projects/Idea.md"
    );
    assert_eq!(
        search(json!({ "properties": { "priority": null } })).await,
        "Projects/Idea.md"
    );
    assert_eq!(
        search(json!({ "properties": { "tags": "project/work" } })).await,
        "Projects/Idea.md"
    );

    // Tags: frontmatter list, frontmatter string, inline, nested, with or without #.
    assert_eq!(
        search(json!({ "tag": "#Idea" })).await,
        "Private/Diary.md\nProjects/Done.md\nProjects/Idea.md"
    );
    assert_eq!(
        search(json!({ "tag": "project" })).await,
        "Projects/Idea.md"
    );

    // Combined filters and folder.
    assert_eq!(
        search(
            json!({ "tag": "idea", "properties": { "status": "active" }, "folder": "Projects" })
        )
        .await,
        "Projects/Idea.md"
    );
    assert_eq!(
        search(json!({ "text": "plan", "properties": { "status": "done" } })).await,
        "Projects/Done.md:4: Finished plan. #idea"
    );
    assert_eq!(
        search(json!({ "text": "plan", "limit": 1 }))
            .await
            .lines()
            .count(),
        2
    );
    assert_eq!(
        search(json!({ "text": "no such text anywhere" })).await,
        "No matches."
    );

    server
        .refused(key, "search", json!({ "folder": "Projects" }))
        .await;
}

#[tokio::test]
async fn scoped_key_cannot_read_find_or_learn_about_files_outside_its_paths() {
    let server = start().await;
    let key = &server.writer;

    let denied = server
        .refused(key, "read_note", json!({ "path": "Private/Diary.md" }))
        .await;
    assert!(denied.contains("Permission denied"));
    // A missing file outside the scope gives the same answer as an existing one.
    let missing = server
        .refused(key, "read_note", json!({ "path": "Private/Nope.md" }))
        .await;
    assert!(missing.contains("Permission denied"));

    assert_eq!(
        server
            .ok(key, "search", json!({ "text": "secret diary" }))
            .await,
        "No matches."
    );
    assert_eq!(
        server
            .ok(
                key,
                "search",
                json!({ "properties": { "status": "active" } })
            )
            .await,
        "Projects/Idea.md"
    );
    assert_eq!(
        server.ok(key, "search", json!({ "tag": "idea" })).await,
        "Projects/Done.md\nProjects/Idea.md"
    );

    let listing = server
        .ok(key, "list_files", json!({ "recursive": true }))
        .await;
    assert!(!listing.contains("Private") && !listing.contains("Welcome"));
}

#[tokio::test]
async fn scoped_key_can_only_write_inside_its_write_paths() {
    let server = start().await;
    let key = &server.writer;
    let new = "Projects/Inbox/new.md";

    server
        .ok(
            key,
            "write_note",
            json!({ "path": new, "content": "one \\theta" }),
        )
        .await;
    server
        .refused(key, "write_note", json!({ "path": new, "content": "two" }))
        .await;
    server
        .ok(
            key,
            "append_note",
            json!({ "path": new, "content": "\ntwo" }),
        )
        .await;
    server
        .ok(
            key,
            "edit_note",
            json!({ "path": new, "old_text": "one", "new_text": "1" }),
        )
        .await;
    assert_eq!(server.file(new), "1 \\theta\ntwo");
    server
        .ok(
            key,
            "write_note",
            json!({ "path": new, "content": "aa", "overwrite": true }),
        )
        .await;
    server
        .refused(
            key,
            "edit_note",
            json!({ "path": new, "old_text": "a", "new_text": "b" }),
        )
        .await;
    server
        .ok(
            key,
            "edit_note",
            json!({ "path": new, "old_text": "a", "new_text": "b", "replace_all": true }),
        )
        .await;
    assert_eq!(server.file(new), "bb");
    server
        .ok(
            key,
            "append_note",
            json!({ "path": "Projects/Inbox/deep/er/created.md", "content": "x" }),
        )
        .await;

    let idea = "Projects/Idea.md";
    for (tool, args) in [
        (
            "write_note",
            json!({ "path": idea, "content": "x", "overwrite": true }),
        ),
        ("append_note", json!({ "path": idea, "content": "x" })),
        (
            "edit_note",
            json!({ "path": idea, "old_text": "Idea", "new_text": "x" }),
        ),
        (
            "write_note",
            json!({ "path": "Projects/Inbox/../../Private/x.md", "content": "x" }),
        ),
        (
            "write_note",
            json!({ "path": "Projects/Inbox/.hidden.md", "content": "x" }),
        ),
        (
            "write_note",
            json!({ "path": "Projects/Inbox/link.md", "content": "x", "overwrite": true }),
        ),
        (
            "append_note",
            json!({ "path": "Projects/Inbox/link.md", "content": "x" }),
        ),
        (
            "write_note",
            json!({ "path": "Projects/Inbox", "content": "x", "overwrite": true }),
        ),
        ("delete_note", json!({ "path": idea })),
        (
            "move_note",
            json!({ "from": new, "to": "Projects/Inbox/moved.md" }),
        ),
    ] {
        server.refused(key, tool, args).await;
    }
    assert!(server.file(idea).ends_with("A secret-free plan.\n"));
    assert_eq!(
        fs::read_to_string(server.dir.path().join("outside.md")).unwrap(),
        "outside the vault"
    );
    assert!(!server.exists("Private/x.md"));
}

#[tokio::test]
async fn delete_removes_exactly_one_file_inside_the_key_scope() {
    let server = start().await;
    let key = &server.writer;

    for path in [
        "Projects/Inbox/*",
        "Projects/Inbox/*.md",
        "Projects/Inbox/todo.m?",
        "Projects/Inbox",
        "Projects/Inbox/",
        "Projects/Inbox/missing.md",
        "Projects/Inbox/link.md",
        "Projects/Inbox/../Idea.md",
        "Projects/Idea.md",
        "Private/Diary.md",
        ".obsidian/app.json",
    ] {
        server
            .refused(key, "delete_note", json!({ "path": path }))
            .await;
    }
    for rel in [
        "Projects/Inbox/todo.md",
        "Projects/Inbox/link.md",
        "Projects/Idea.md",
        "Private/Diary.md",
        ".obsidian/app.json",
    ] {
        assert!(server.exists(rel), "{rel} should still exist");
    }
    assert!(server.dir.path().join("outside.md").exists());

    assert_eq!(
        server
            .ok(
                key,
                "delete_note",
                json!({ "path": "Projects/Inbox/todo.md" })
            )
            .await,
        "Deleted Projects/Inbox/todo.md"
    );
    assert!(!server.exists("Projects/Inbox/todo.md"));
    assert!(server.exists("Projects/Inbox"));
    server
        .refused(
            key,
            "delete_note",
            json!({ "path": "Projects/Inbox/todo.md" }),
        )
        .await;

    // Keys without both read and write access are not offered the tool.
    for key in [&server.reader, &server.dropbox] {
        let text = server
            .refused(key, "delete_note", json!({ "path": "Welcome.md" }))
            .await;
        assert_eq!(text, "Unknown tool: delete_note");
    }
    assert!(server.exists("Welcome.md"));
}

#[tokio::test]
async fn write_only_key_can_drop_files_but_not_read_them_back() {
    let server = start().await;
    let key = &server.dropbox;

    assert_eq!(
        server.tool_names(key).await,
        ["append_note", "get_permissions", "write_note"]
    );
    server
        .ok(
            key,
            "append_note",
            json!({ "path": "Projects/Inbox/todo.md", "content": "- eggs\n" }),
        )
        .await;
    assert_eq!(
        server.file("Projects/Inbox/todo.md"),
        "- buy milk\n- eggs\n"
    );
    server
        .refused(
            key,
            "read_note",
            json!({ "path": "Projects/Inbox/todo.md" }),
        )
        .await;
    server
        .refused(
            key,
            "edit_note",
            json!({ "path": "Projects/Inbox/todo.md", "old_text": "milk", "new_text": "x" }),
        )
        .await;
}

#[tokio::test]
async fn revoking_a_key_takes_effect_immediately_and_calls_are_audited() {
    let server = start().await;
    let temp = server
        .keys()
        .add("temp", vec!["**".to_string()], vec![])
        .unwrap();
    assert!(
        server
            .ok(&temp, "get_permissions", json!({}))
            .await
            .contains("Key: temp")
    );

    let rotated = server.keys().rotate("temp").unwrap();
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    assert_eq!(server.post(&temp, body.clone()).await.status(), 401);
    assert_eq!(server.post(&rotated, body.clone()).await.status(), 200);
    server.keys().revoke("temp").unwrap();
    assert_eq!(server.post(&rotated, body).await.status(), 401);

    server
        .ok(
            &server.writer,
            "write_note",
            json!({ "path": "Projects/Inbox/a.md", "content": "private words" }),
        )
        .await;
    server
        .ok(
            &server.reader,
            "read_note",
            json!({ "path": "Private/Diary.md" }),
        )
        .await;
    let log = fs::read_to_string(server.dir.path().join("audit.log")).unwrap();
    assert!(log.contains(r#""key":"writer""#) && log.contains(r#""tool":"write_note""#));
    assert!(log.contains(r#""args":{"path":"Projects/Inbox/a.md"}"#));
    assert!(log.contains(r#""event":"auth_failed""#));
    // Other MCP messages are logged too; tool calls only once, by the tool handler.
    assert!(log.contains(r#""key":"temp","method":"tools/list""#));
    assert_eq!(log.matches(r#""tool":"write_note""#).count(), 1);
    assert!(!log.contains(r#""method":"tools/call""#));
    // Note contents and key secrets never end up in the log.
    assert!(
        !log.contains("private words") && !log.contains("my secret diary") && !log.contains("obs_")
    );
}
