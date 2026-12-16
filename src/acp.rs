use crate::config::{AgentSpec, PermissionMode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tracing::{debug, error, warn};
use uuid::Uuid;

/// Events emitted over a session's SSE stream and recorded in session history.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEvent {
    UserPrompt {
        prompt: String,
    },
    Notification {
        method: String,
        params: Value,
    },
    PermissionRequested {
        perm_id: String,
        params: Value,
    },
    PermissionResolved {
        perm_id: String,
        option_id: Option<String>,
        cancelled: bool,
    },
    TurnCompleted {
        result: Value,
    },
    Error {
        message: String,
    },
    AgentExited {
        status: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingPermissionInfo {
    pub perm_id: String,
    pub params: Value,
}

struct PendingPermission {
    info: PendingPermissionInfo,
    responder: oneshot::Sender<PermissionDecision>,
}

#[derive(Debug, Clone)]
pub struct PermissionDecision {
    pub option_id: Option<String>,
    pub cancelled: bool,
}

/// Asynchronous JSON-RPC 2.0 over `stdio` client for a single ACP agent subprocess.
pub struct AcpClient {
    next_id: AtomicU64,
    outbound_tx: mpsc::UnboundedSender<String>,
    pending_requests: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>,
    pending_permissions: Arc<Mutex<HashMap<String, PendingPermission>>>,
    history: Arc<Mutex<Vec<SessionEvent>>>,
    events_tx: broadcast::Sender<SessionEvent>,
    child: Mutex<Child>,
}

impl AcpClient {
    /// Spawn the ACP agent subprocess in `cwd` and start its stdio reader/writer tasks.
    pub async fn spawn(
        spec: &AgentSpec,
        cwd: &Path,
        permission_mode: PermissionMode,
    ) -> Result<Arc<Self>, String> {
        let mut cmd = Command::new(&spec.command);
        cmd.args(&spec.args)
            .current_dir(cwd)
            .envs(&spec.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "failed to spawn agent '{}' ({} {:?}): {e}",
                spec.id, spec.command, spec.args
            )
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "failed to capture agent stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "failed to capture agent stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "failed to capture agent stderr".to_string())?;

        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let (events_tx, _) = broadcast::channel(256);
        let history: Arc<Mutex<Vec<SessionEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_requests: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_permissions: Arc<Mutex<HashMap<String, PendingPermission>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let client = Arc::new(Self {
            next_id: AtomicU64::new(1),
            outbound_tx,
            pending_requests: pending_requests.clone(),
            pending_permissions: pending_permissions.clone(),
            history: history.clone(),
            events_tx: events_tx.clone(),
            child: Mutex::new(child),
        });

        // Writer task: flushes newline-delimited JSON-RPC messages to agent stdin.
        tokio::spawn(async move {
            let mut writer = BufWriter::new(stdin);
            while let Some(line) = outbound_rx.recv().await {
                if let Err(e) = writer.write_all(line.as_bytes()).await {
                    error!("failed writing to agent stdin: {e}");
                    break;
                }
                if let Err(e) = writer.write_all(b"\n").await {
                    error!("failed writing newline to agent stdin: {e}");
                    break;
                }
                if let Err(e) = writer.flush().await {
                    error!("failed flushing agent stdin: {e}");
                    break;
                }
            }
        });

        // Stderr logger task.
        let agent_id_err = spec.id.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                debug!(agent = %agent_id_err, stderr = %line, "agent stderr");
            }
        });

        // Stdout reader task: dispatches responses, notifications, and reverse requests.
        let outbound_tx_clone = client.outbound_tx.clone();
        let agent_id_out = spec.id.clone();
        let history_out = history.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let msg: Value = match serde_json::from_str(trimmed) {
                    Ok(v) => v,
                    Err(e) => {
                        warn!(agent = %agent_id_out, "ignoring non-JSON stdout line: {e}");
                        continue;
                    }
                };

                let has_method = msg.get("method").and_then(|m| m.as_str()).is_some();
                let id_val = msg.get("id").cloned();

                match (id_val, has_method) {
                    // Response to our request
                    (Some(id), false) => {
                        if let Some(num_id) = id.as_u64()
                            && let Some(tx) = pending_requests.lock().await.remove(&num_id)
                        {
                            if let Some(err) = msg.get("error") {
                                let _ = tx.send(Err(err.to_string()));
                            } else {
                                let res = msg.get("result").cloned().unwrap_or(Value::Null);
                                let _ = tx.send(Ok(res));
                            }
                        }
                    }
                    // Reverse request from agent (e.g. session/request_permission)
                    (Some(id), true) => {
                        let method = msg["method"].as_str().unwrap_or_default().to_string();
                        let params = msg.get("params").cloned().unwrap_or(Value::Null);
                        handle_reverse_request(
                            id,
                            method,
                            params,
                            permission_mode,
                            outbound_tx_clone.clone(),
                            pending_permissions.clone(),
                            events_tx.clone(),
                            history_out.clone(),
                        )
                        .await;
                    }
                    // Notification from agent (e.g. session/update)
                    (None, true) => {
                        let method = msg["method"].as_str().unwrap_or_default().to_string();
                        let params = msg.get("params").cloned().unwrap_or(Value::Null);
                        record_event(
                            &history_out,
                            &events_tx,
                            SessionEvent::Notification { method, params },
                        )
                        .await;
                    }
                    _ => {
                        warn!(agent = %agent_id_out, "unrecognized JSON-RPC frame: {msg}");
                    }
                }
            }

            record_event(
                &history_out,
                &events_tx,
                SessionEvent::AgentExited {
                    status: "stdout closed".to_string(),
                },
            )
            .await;
        });

        Ok(client)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.events_tx.subscribe()
    }

    pub async fn history(&self) -> Vec<SessionEvent> {
        self.history.lock().await.clone()
    }

    pub async fn initialize(&self) -> Result<Value, String> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": {
                    "name": "acp-rest-platform",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "clientCapabilities": {}
            }),
        )
        .await
    }

    pub async fn authenticate(&self, method_id: &str) -> Result<Value, String> {
        self.request(
            "authenticate",
            json!({
                "methodId": method_id,
            }),
        )
        .await
    }

    pub async fn session_new(
        &self,
        cwd: &Path,
        mcp_servers: Vec<Value>,
    ) -> Result<String, String> {
        let cwd_str = cwd
            .canonicalize()
            .unwrap_or_else(|_| cwd.to_path_buf())
            .to_string_lossy()
            .to_string();

        // Strip Windows verbatim prefix `\\?\` if present, as some CLIs don't like it.
        let clean_cwd = cwd_str.strip_prefix(r"\\?\").unwrap_or(&cwd_str);

        let res = self
            .request(
                "session/new",
                json!({
                    "cwd": clean_cwd,
                    "mcpServers": mcp_servers,
                }),
            )
            .await?;

        res.get("sessionId")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| format!("missing sessionId in session/new response: {res}"))
    }

    pub async fn session_prompt(
        &self,
        acp_session_id: &str,
        prompt_text: &str,
    ) -> Result<Value, String> {
        record_event(
            &self.history,
            &self.events_tx,
            SessionEvent::UserPrompt {
                prompt: prompt_text.to_string(),
            },
        )
        .await;

        let res = self
            .request(
                "session/prompt",
                json!({
                    "sessionId": acp_session_id,
                    "prompt": [
                        {
                            "type": "text",
                            "text": prompt_text
                        }
                    ]
                }),
            )
            .await;

        match &res {
            Ok(val) => {
                record_event(
                    &self.history,
                    &self.events_tx,
                    SessionEvent::TurnCompleted {
                        result: val.clone(),
                    },
                )
                .await;
            }
            Err(err) => {
                record_event(
                    &self.history,
                    &self.events_tx,
                    SessionEvent::Error {
                        message: err.clone(),
                    },
                )
                .await;
            }
        }
        res
    }

    pub fn session_cancel(&self, acp_session_id: &str) -> Result<(), String> {
        self.notify(
            "session/cancel",
            json!({
                "sessionId": acp_session_id
            }),
        )
    }

    pub async fn session_close(&self, acp_session_id: &str) {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            self.request(
                "session/close",
                json!({
                    "sessionId": acp_session_id
                }),
            ),
        )
        .await;
    }

    pub async fn pending_permissions(&self) -> Vec<PendingPermissionInfo> {
        self.pending_permissions
            .lock()
            .await
            .values()
            .map(|p| p.info.clone())
            .collect()
    }

    pub async fn resolve_permission(
        &self,
        perm_id: &str,
        option_id: Option<String>,
        cancelled: bool,
    ) -> Result<(), String> {
        let pending = self
            .pending_permissions
            .lock()
            .await
            .remove(perm_id)
            .ok_or_else(|| format!("pending permission '{perm_id}' not found"))?;

        pending
            .responder
            .send(PermissionDecision {
                option_id: option_id.clone(),
                cancelled,
            })
            .map_err(|_| "permission waiter already dropped".to_string())?;

        record_event(
            &self.history,
            &self.events_tx,
            SessionEvent::PermissionResolved {
                perm_id: perm_id.to_string(),
                option_id,
                cancelled,
            },
        )
        .await;
        Ok(())
    }

    pub async fn shutdown(&self) {
        let mut child = self.child.lock().await;
        let _ = child.kill().await;
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending_requests.lock().await.insert(id, tx);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload).map_err(|e| e.to_string())?;

        if let Err(e) = self.outbound_tx.send(line) {
            self.pending_requests.lock().await.remove(&id);
            return Err(format!("agent stdin closed: {e}"));
        }

        rx.await
            .map_err(|_| "agent closed connection before responding".to_string())?
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
        self.outbound_tx
            .send(line)
            .map_err(|e| format!("agent stdin closed: {e}"))
    }
}

async fn record_event(
    history: &Arc<Mutex<Vec<SessionEvent>>>,
    events_tx: &broadcast::Sender<SessionEvent>,
    event: SessionEvent,
) {
    history.lock().await.push(event.clone());
    let _ = events_tx.send(event);
}

async fn handle_reverse_request(
    id: Value,
    method: String,
    params: Value,
    permission_mode: PermissionMode,
    outbound_tx: mpsc::UnboundedSender<String>,
    pending_permissions: Arc<Mutex<HashMap<String, PendingPermission>>>,
    events_tx: broadcast::Sender<SessionEvent>,
    history: Arc<Mutex<Vec<SessionEvent>>>,
) {
    if method != "session/request_permission" {
        let resp = json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not supported by client: {method}")
            }
        });
        if let Ok(line) = serde_json::to_string(&resp) {
            let _ = outbound_tx.send(line);
        }
        return;
    }

    if permission_mode == PermissionMode::AutoApprove {
        let chosen = pick_allow_option(&params);
        let result = match chosen {
            Some(opt_id) => json!({
                "outcome": {
                    "outcome": "selected",
                    "optionId": opt_id
                }
            }),
            None => json!({
                "outcome": {
                    "outcome": "cancelled"
                }
            }),
        };
        send_rpc_result(&outbound_tx, id, result);
        return;
    }

    // Interactive mode: park a oneshot and notify SSE listeners.
    let perm_id = Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel::<PermissionDecision>();
    let info = PendingPermissionInfo {
        perm_id: perm_id.clone(),
        params: params.clone(),
    };
    pending_permissions
        .lock()
        .await
        .insert(perm_id.clone(), PendingPermission { info, responder: tx });

    record_event(
        &history,
        &events_tx,
        SessionEvent::PermissionRequested {
            perm_id: perm_id.clone(),
            params,
        },
    )
    .await;

    tokio::spawn(async move {
        let result = match rx.await {
            Ok(PermissionDecision {
                option_id: Some(opt_id),
                cancelled: false,
            }) => json!({
                "outcome": {
                    "outcome": "selected",
                    "optionId": opt_id
                }
            }),
            _ => json!({
                "outcome": {
                    "outcome": "cancelled"
                }
            }),
        };
        send_rpc_result(&outbound_tx, id, result);
    });
}

fn send_rpc_result(outbound_tx: &mpsc::UnboundedSender<String>, id: Value, result: Value) {
    let resp = json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    });
    if let Ok(line) = serde_json::to_string(&resp) {
        let _ = outbound_tx.send(line);
    }
}

fn pick_allow_option(params: &Value) -> Option<String> {
    let options = params.get("options")?.as_array()?;
    let preferred = ["allow_always", "allow_once", "allow"];
    for kind in preferred {
        if let Some(opt) = options
            .iter()
            .find(|o| o.get("kind").and_then(|k| k.as_str()) == Some(kind))
            && let Some(id) = opt.get("optionId").and_then(|i| i.as_str())
        {
            return Some(id.to_string());
        }
    }
    options
        .first()
        .and_then(|o| o.get("optionId"))
        .and_then(|i| i.as_str())
        .map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_allow_always_then_allow_once() {
        let params = json!({
            "options": [
                { "optionId": "reject-once", "kind": "reject_once" },
                { "optionId": "allow-once", "kind": "allow_once" },
                { "optionId": "allow-always", "kind": "allow_always" }
            ]
        });
        assert_eq!(pick_allow_option(&params).as_deref(), Some("allow-always"));
    }
}

