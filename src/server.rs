use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};

use crate::acl::{Grant, ToolError};
use crate::audit::Audit;
use crate::keys::KeyStore;
use crate::tools;
use crate::vault::Vault;

/// Everything the server needs, shared between all requests.
pub struct AppState {
    pub vault: Vault,
    pub keys: KeyStore,
    pub audit: Audit,
}

/// Builds the HTTP app: `/mcp` (needs a key) and `/healthz` (open).
pub fn router(state: Arc<AppState>) -> Router {
    // Stateless: every request stands on its own and is answered with plain JSON.
    // Host checking is off because the server is meant to sit behind a reverse
    // proxy with its own domain; the API key is what protects it.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .disable_allowed_hosts();
    let handler_state = state.clone();
    let mcp = StreamableHttpService::new(
        move || {
            Ok(VaultServer {
                state: handler_state.clone(),
            })
        },
        Arc::new(NeverSessionManager::default()),
        config,
    );

    Router::new()
        .nest_service("/mcp", mcp)
        .layer(middleware::from_fn_with_state(state, authenticate))
        .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
}

/// Checks the `Authorization: Bearer <key>` header. On success the key's
/// permissions travel with the request, so the MCP handler can find them.
async fn authenticate(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim);

    let grant = token
        .and_then(|token| state.keys.find(token))
        .and_then(|key| Grant::new(key.name, key.read, key.write).ok());

    match grant {
        Some(grant) => {
            let (parts, body) = request.into_parts();
            let Ok(bytes) = to_bytes(body, MAX_BODY_BYTES).await else {
                state
                    .audit
                    .log(json!({ "key": grant.name, "event": "request_too_large" }));
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    Json(json!({ "error": "Request is too large" })),
                )
                    .into_response();
            };
            log_request(&state.audit, &grant.name, parts.method.as_str(), &bytes);
            let mut request = Request::from_parts(parts, Body::from(bytes));
            request.extensions_mut().insert(Arc::new(grant));
            next.run(request).await
        }
        None => {
            state
                .audit
                .log(json!({ "key": null, "event": "auth_failed" }));
            (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                Json(json!({ "error": "Missing or invalid API key" })),
            )
                .into_response()
        }
    }
}

/// Largest request body accepted: room for a 5 MB note plus JSON escaping.
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Logs every MCP message in an authenticated request, except tool calls,
/// which [`VaultServer::call_tool`] logs itself with their arguments and outcome.
fn log_request(audit: &Audit, key: &str, http_method: &str, body: &[u8]) {
    if http_method != "POST" {
        audit.log(json!({ "key": key, "event": "http", "method": http_method }));
        return;
    }
    let messages = match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(batch)) => batch,
        Ok(message) => vec![message],
        Err(_) => {
            audit.log(json!({ "key": key, "event": "invalid_json" }));
            return;
        }
    };
    for message in messages {
        let method = message.get("method").and_then(Value::as_str);
        match method {
            Some("tools/call") => {}
            Some(method) => {
                let mut entry = json!({ "key": key, "event": "mcp", "method": method });
                // Show which client connected, e.g. "claude-code 2.1.0".
                if method == "initialize"
                    && let Some(client) = message.pointer("/params/clientInfo")
                {
                    entry["client"] = client.clone();
                }
                audit.log(entry);
            }
            // A response from the client to a server request; nothing to log.
            None => {}
        }
    }
}

/// The MCP side: answers "which tools are there" and "call this tool".
struct VaultServer {
    state: Arc<AppState>,
}

/// The permissions that [`authenticate`] attached to this HTTP request.
fn grant_of(context: &RequestContext<RoleServer>) -> Result<Arc<Grant>, ErrorData> {
    context
        .extensions
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Arc<Grant>>())
        .cloned()
        .ok_or_else(|| ErrorData::internal_error("request is not authenticated", None))
}

impl ServerHandler for VaultServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("obsidian-vault", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Access to an Obsidian vault of Markdown notes. Paths are relative to the vault root. \
                 This API key is limited to certain paths; call get_permissions to see them.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let grant = grant_of(&context)?;
        Ok(ListToolsResult::with_all_items(tools::available(&grant)))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let grant = grant_of(&context)?;
        let state = self.state.clone();
        let name = request.name.to_string();
        let args = request.arguments.unwrap_or_default();

        // What goes into the audit log: the arguments minus anything holding note text.
        let mut logged = args.clone();
        for field in ["content", "old_text", "new_text"] {
            logged.remove(field);
        }

        // File access blocks, so it runs on a thread meant for blocking work.
        let outcome = {
            let (state, grant, name) = (state.clone(), grant.clone(), name.clone());
            tokio::task::spawn_blocking(move || tools::call(&state.vault, &grant, &name, args))
                .await
                .map_err(|err| ErrorData::internal_error(format!("tool crashed: {err}"), None))?
        };

        let mut entry = json!({ "key": grant.name, "tool": name, "args": Value::Object(logged) });
        let result = match outcome {
            Ok(text) => {
                entry["ok"] = json!(true);
                CallToolResult::success(vec![ContentBlock::text(text)])
            }
            Err(err) => {
                entry["ok"] = json!(false);
                entry["error"] = json!(err.to_string());
                let shown = match &err {
                    ToolError::User(message) => message.clone(),
                    ToolError::Internal(_) => "Internal error".to_string(),
                };
                CallToolResult::error(vec![ContentBlock::text(shown)])
            }
        };
        state.audit.log(entry);
        Ok(result.into())
    }
}
