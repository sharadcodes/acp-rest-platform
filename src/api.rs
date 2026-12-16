use crate::acp::{AcpClient, PendingPermissionInfo, SessionEvent};
use crate::config::{AgentSpec, AppConfig, PermissionMode, resolve_agent_in_map};
use crate::repos::{ClonedRepo, RepoSpec, RepoStatus, collect_repo_statuses, prepare_workspace};
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::stream::Stream;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub agents: Arc<RwLock<HashMap<String, AgentSpec>>>,
    pub sessions: Arc<RwLock<HashMap<String, Arc<AgentSession>>>>,
    pub logins: Arc<RwLock<HashMap<String, Arc<LoginRun>>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginStatus {
    Pending,
    Completed,
    Failed,
}

pub struct LoginRun {
    pub login_id: String,
    pub agent: String,
    pub stdin_tx: tokio::sync::mpsc::UnboundedSender<String>,
    pub state: tokio::sync::Mutex<LoginRunState>,
}

pub struct LoginRunState {
    pub status: LoginStatus,
    pub output: String,
    pub exit_code: Option<i32>,
}

#[derive(Deserialize)]
pub struct LoginInputRequest {
    pub input: String,
}

#[derive(Serialize)]
pub struct LoginResponse {
    pub login_id: String,
    pub agent: String,
    pub status: LoginStatus,
    pub urls: Vec<String>,
    pub output: String,
    pub exit_code: Option<i32>,
}

#[derive(Deserialize, Default)]
pub struct LoginRequest {
    #[serde(default)]
    pub args: Option<Vec<String>>,
    #[serde(default)]
    pub wait_ms: Option<u64>,
}

pub struct AgentSession {
    pub id: String,
    pub agent_id: String,
    pub acp_session_id: String,
    pub cwd: PathBuf,
    pub owns_workspace: bool,
    pub repos: Vec<ClonedRepo>,
    pub permission_mode: PermissionMode,
    pub client: Arc<AcpClient>,
}

#[derive(Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub agent: String,
    pub acp_session_id: String,
    pub cwd: PathBuf,
    pub repos: Vec<ClonedRepo>,
    pub permission_mode: PermissionMode,
    pub pending_permissions: Vec<PendingPermissionInfo>,
}

#[derive(Deserialize)]
pub struct CreateSessionRequest {
    pub agent: String,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub repos: Vec<RepoSpec>,
    #[serde(default)]
    pub mcp_servers: Vec<Value>,
    #[serde(default)]
    pub permission_mode: Option<PermissionMode>,
    #[serde(default)]
    pub auth_method: Option<String>,
}

#[derive(Deserialize)]
pub struct PromptRequest {
    pub prompt: String,
    #[serde(default, rename = "async")]
    pub run_async: bool,
}

#[derive(Deserialize)]
pub struct ResolvePermissionRequest {
    #[serde(default)]
    pub option_id: Option<String>,
    #[serde(default)]
    pub cancelled: bool,
}

pub fn build_router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/agents", get(list_agents).post(register_agent))
        .route("/agents/{id}", get(get_agent).put(update_agent).delete(delete_agent))
        .route("/agents/{id}/login", post(start_agent_login))
        .route("/agents/logins/{login_id}", get(get_login_status))
        .route("/agents/logins/{login_id}/input", post(send_login_input))
        .route("/sessions", get(list_sessions).post(create_session))
        .route("/sessions/{id}", get(get_session).delete(delete_session))
        .route("/sessions/{id}/prompt", post(send_prompt))
        .route("/sessions/{id}/cancel", post(cancel_prompt))
        .route("/sessions/{id}/history", get(get_session_history))
        .route("/sessions/{id}/events", get(stream_events))
        .route(
            "/sessions/{id}/permissions/{perm_id}",
            post(resolve_permission),
        )
        .route("/sessions/{id}/repos/status", get(repo_statuses))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

    Router::new()
        .route("/", get(ui_index))
        .route("/health", get(health))
        .merge(protected)
        .with_state(state)
}

async fn ui_index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let Some(expected) = &state.config.api_key else {
        return Ok(next.run(req).await);
    };

    let provided = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));

    if provided == Some(expected.as_str()) {
        Ok(next.run(req).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

async fn list_agents(State(state): State<AppState>) -> Json<Vec<AgentSpec>> {
    let mut agents: Vec<AgentSpec> = state.agents.read().await.values().cloned().collect();
    agents.sort_by(|a, b| a.id.cmp(&b.id));
    Json(agents)
}

async fn register_agent(
    State(state): State<AppState>,
    Json(spec): Json<AgentSpec>,
) -> Result<(StatusCode, Json<AgentSpec>), (StatusCode, Json<Value>)> {
    if spec.id.trim().is_empty() || spec.command.trim().is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "agent 'id' and 'command' must be non-empty".to_string(),
        ));
    }
    state
        .agents
        .write()
        .await
        .insert(spec.id.clone(), spec.clone());
    Ok((StatusCode::CREATED, Json(spec)))
}

async fn get_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AgentSpec>, (StatusCode, Json<Value>)> {
    let agents = state.agents.read().await;
    let spec = resolve_agent_in_map(&agents, &id)
        .cloned()
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, format!("agent '{id}' not found")))?;
    Ok(Json(spec))
}

async fn update_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(mut spec): Json<AgentSpec>,
) -> Result<Json<AgentSpec>, (StatusCode, Json<Value>)> {
    if spec.command.trim().is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "agent 'command' must be non-empty".to_string(),
        ));
    }
    spec.id = id.clone();
    state.agents.write().await.insert(id, spec.clone());
    Ok(Json(spec))
}

async fn delete_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    state
        .agents
        .write()
        .await
        .remove(&id)
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, format!("agent '{id}' not found")))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn start_agent_login(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<LoginRequest>>,
) -> Result<Json<LoginResponse>, (StatusCode, Json<Value>)> {
    let spec = {
        let agents = state.agents.read().await;
        resolve_agent_in_map(&agents, &id).cloned()
    }
    .ok_or_else(|| api_error(StatusCode::NOT_FOUND, format!("agent '{id}' not found")))?;

    let req = body.map(|Json(b)| b).unwrap_or_default();
    let args = req.args.unwrap_or_else(|| spec.login_args.clone());
    if args.is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            format!(
                "agent '{}' has no interactive login command configured; set its API key via environment variables or pass explicit login 'args'",
                spec.id
            ),
        ));
    }

    let cmd_name = spec.login_command.as_deref().unwrap_or(&spec.command);
    let mut cmd = tokio::process::Command::new(cmd_name);
    cmd.args(&args)
        .envs(&spec.env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        api_error(
            StatusCode::BAD_GATEWAY,
            format!("failed to start login command '{cmd_name}': {e}"),
        )
    })?;

    let child_stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (stdin_tx, mut stdin_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    if let Some(mut stdin) = child_stdin {
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            while let Some(line) = stdin_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });
    }

    let login_id = Uuid::new_v4().to_string();
    let run = Arc::new(LoginRun {
        login_id: login_id.clone(),
        agent: spec.id.clone(),
        stdin_tx,
        state: tokio::sync::Mutex::new(LoginRunState {
            status: LoginStatus::Pending,
            output: String::new(),
            exit_code: None,
        }),
    });

    state.logins.write().await.insert(login_id, run.clone());

    if let Some(out) = stdout {
        spawn_line_reader(out, run.clone());
    }
    if let Some(err) = stderr {
        spawn_line_reader(err, run.clone());
    }

    let run_wait = run.clone();
    tokio::spawn(async move {
        match child.wait().await {
            Ok(status) => {
                let mut st = run_wait.state.lock().await;
                st.exit_code = status.code();
                st.status = if status.success() {
                    LoginStatus::Completed
                } else {
                    LoginStatus::Failed
                };
            }
            Err(e) => {
                let mut st = run_wait.state.lock().await;
                st.status = LoginStatus::Failed;
                st.output.push_str(&format!("\nwait error: {e}"));
            }
        }
    });

    // Wait briefly so the CLI prints its OAuth URL / device code before we respond.
    let wait_ms = req.wait_ms.unwrap_or(2500).min(15_000);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    loop {
        {
            let st = run.state.lock().await;
            if !matches!(st.status, LoginStatus::Pending) || st.output.contains("http") {
                break;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }

    Ok(Json(build_login_response(&run).await))
}

async fn get_login_status(
    State(state): State<AppState>,
    Path(login_id): Path<String>,
) -> Result<Json<LoginResponse>, (StatusCode, Json<Value>)> {
    let run = state
        .logins
        .read()
        .await
        .get(&login_id)
        .cloned()
        .ok_or_else(|| {
            api_error(
                StatusCode::NOT_FOUND,
                format!("login '{login_id}' not found"),
            )
        })?;
    Ok(Json(build_login_response(&run).await))
}

async fn send_login_input(
    State(state): State<AppState>,
    Path(login_id): Path<String>,
    Json(req): Json<LoginInputRequest>,
) -> Result<Json<LoginResponse>, (StatusCode, Json<Value>)> {
    let run = state
        .logins
        .read()
        .await
        .get(&login_id)
        .cloned()
        .ok_or_else(|| {
            api_error(
                StatusCode::NOT_FOUND,
                format!("login '{login_id}' not found"),
            )
        })?;
    run.stdin_tx
        .send(req.input)
        .map_err(|_| api_error(StatusCode::BAD_REQUEST, "login process already exited".to_string()))?;
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    Ok(Json(build_login_response(&run).await))
}

async fn build_login_response(run: &LoginRun) -> LoginResponse {
    let st = run.state.lock().await;
    let urls = extract_urls(&st.output);
    LoginResponse {
        login_id: run.login_id.clone(),
        agent: run.agent.clone(),
        status: st.status.clone(),
        urls,
        output: st.output.clone(),
        exit_code: st.exit_code,
    }
}

fn spawn_line_reader<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    reader: R,
    run: Arc<LoginRun>,
) {
    tokio::spawn(async move {
        use tokio::io::AsyncBufReadExt;
        let mut lines = tokio::io::BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut st = run.state.lock().await;
            if !st.output.is_empty() {
                st.output.push('\n');
            }
            st.output.push_str(&line);
        }
    });
}

fn extract_urls(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter_map(|token| {
            let trimmed = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | ',' | '.' | '<' | '>'));
            if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
                Some(trimmed.to_string())
            } else {
                None
            }
        })
        .collect()
}

async fn create_session(
    State(state): State<AppState>,
    Json(req): Json<CreateSessionRequest>,
) -> Result<(StatusCode, Json<SessionSummary>), (StatusCode, Json<Value>)> {
    let spec = {
        let agents = state.agents.read().await;
        resolve_agent_in_map(&agents, &req.agent).cloned()
    }
    .ok_or_else(|| {
        api_error(
            StatusCode::BAD_REQUEST,
            format!("unknown agent '{}'", req.agent),
        )
    })?;

    let session_id = Uuid::new_v4().to_string();
    let permission_mode = req
        .permission_mode
        .unwrap_or(state.config.default_permission_mode);

    let (cwd, repos, owns_workspace) = if !req.repos.is_empty() {
        let base_dir = req
            .cwd
            .unwrap_or_else(|| state.config.workspaces_dir.clone());
        let (ws, cloned) =
            prepare_workspace(&base_dir, &session_id, &req.repos, &state.config.git_credentials)
                .await
                .map_err(|e| api_error(StatusCode::BAD_REQUEST, e))?;
        (ws, cloned, true)
    } else if let Some(cwd) = req.cwd {
        tokio::fs::create_dir_all(&cwd)
            .await
            .map_err(|e| api_error(StatusCode::BAD_REQUEST, format!("invalid cwd: {e}")))?;
        (cwd, Vec::new(), false)
    } else {
        let ws = state.config.workspaces_dir.join(&session_id);
        tokio::fs::create_dir_all(&ws).await.map_err(|e| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to create workspace: {e}"),
            )
        })?;
        (ws, Vec::new(), true)
    };

    let client = AcpClient::spawn(&spec, &cwd, permission_mode)
        .await
        .map_err(|e| api_error(StatusCode::BAD_GATEWAY, e))?;

    if let Err(e) = client.initialize().await {
        client.shutdown().await;
        return Err(api_error(
            StatusCode::BAD_GATEWAY,
            format!("ACP initialize failed: {e}"),
        ));
    }

    if let Some(method_id) = &req.auth_method
        && let Err(e) = client.authenticate(method_id).await
    {
        client.shutdown().await;
        return Err(api_error(
            StatusCode::BAD_GATEWAY,
            format!("ACP authenticate failed: {e}"),
        ));
    }

    let acp_session_id = match client.session_new(&cwd, req.mcp_servers).await {
        Ok(id) => id,
        Err(e) => {
            client.shutdown().await;
            return Err(api_error(
                StatusCode::BAD_GATEWAY,
                format!("ACP session/new failed: {e}"),
            ));
        }
    };

    let session = Arc::new(AgentSession {
        id: session_id.clone(),
        agent_id: spec.id,
        acp_session_id,
        cwd,
        owns_workspace,
        repos,
        permission_mode,
        client,
    });

    state
        .sessions
        .write()
        .await
        .insert(session_id, session.clone());

    let summary = session_summary(&session).await;
    Ok((StatusCode::CREATED, Json(summary)))
}

async fn list_sessions(State(state): State<AppState>) -> Json<Vec<SessionSummary>> {
    let sessions: Vec<Arc<AgentSession>> =
        state.sessions.read().await.values().cloned().collect();
    let mut out = Vec::with_capacity(sessions.len());
    for s in sessions {
        out.push(session_summary(&s).await);
    }
    Json(out)
}

async fn get_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionSummary>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    Ok(Json(session_summary(&session).await))
}

async fn delete_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    let session = state
        .sessions
        .write()
        .await
        .remove(&id)
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, format!("session '{id}' not found")))?;

    tokio::spawn(async move {
        session.client.session_close(&session.acp_session_id).await;
        session.client.shutdown().await;

        if session.owns_workspace && session.cwd.exists() {
            for _ in 0..5 {
                if tokio::fs::remove_dir_all(&session.cwd).await.is_ok() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }

        let _ = cleanup_agent_session_data(&session.agent_id, &session.acp_session_id).await;
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "status": "deleting",
            "session_id": id,
        })),
    ))
}

async fn cleanup_agent_session_data(agent_id: &str, acp_session_id: &str) -> bool {
    if agent_id != "agy" {
        return false;
    }
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return false;
    };
    let agy_dir = PathBuf::from(home).join(".gemini").join("antigravity-cli");
    let mut removed_any = false;

    let brain_dir = agy_dir.join("brain").join(acp_session_id);
    if brain_dir.exists() && tokio::fs::remove_dir_all(&brain_dir).await.is_ok() {
        removed_any = true;
    }

    for sub in ["conversations", "annotations", "implicit"] {
        let dir = agy_dir.join(sub);
        if let Ok(mut entries) = tokio::fs::read_dir(&dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                if let Some(name) = entry.file_name().to_str()
                    && name.starts_with(acp_session_id)
                {
                    let p = entry.path();
                    let ok = if p.is_dir() {
                        tokio::fs::remove_dir_all(&p).await.is_ok()
                    } else {
                        tokio::fs::remove_file(&p).await.is_ok()
                    };
                    if ok {
                        removed_any = true;
                    }
                }
            }
        }
    }

    removed_any
}

async fn send_prompt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<PromptRequest>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;

    if req.run_async {
        let s = session.clone();
        let prompt = req.prompt;
        tokio::spawn(async move {
            let _ = s.client.session_prompt(&s.acp_session_id, &prompt).await;
        });
        return Ok((
            StatusCode::ACCEPTED,
            Json(json!({
                "status": "accepted",
                "session_id": session.id,
                "acp_session_id": session.acp_session_id
            })),
        )
            .into_response());
    }

    let result = session
        .client
        .session_prompt(&session.acp_session_id, &req.prompt)
        .await
        .map_err(|e| api_error(StatusCode::BAD_GATEWAY, e))?;

    Ok(Json(json!({
        "session_id": session.id,
        "acp_session_id": session.acp_session_id,
        "result": result,
    }))
    .into_response())
}

async fn cancel_prompt(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    session
        .client
        .session_cancel(&session.acp_session_id)
        .map_err(|e| api_error(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!({ "status": "cancelled" })))
}

async fn get_session_history(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    let events = session.client.history().await;
    Ok(Json(json!({
        "session_id": session.id,
        "acp_session_id": session.acp_session_id,
        "events": events,
    })))
}

async fn stream_events(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    let rx = session.client.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(ev) => {
            let event_name = match &ev {
                SessionEvent::UserPrompt { .. } => "user_prompt",
                SessionEvent::Notification { .. } => "notification",
                SessionEvent::PermissionRequested { .. } => "permission_requested",
                SessionEvent::PermissionResolved { .. } => "permission_resolved",
                SessionEvent::TurnCompleted { .. } => "turn_completed",
                SessionEvent::Error { .. } => "error",
                SessionEvent::AgentExited { .. } => "agent_exited",
            };
            let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
            Some(Ok(Event::default().event(event_name).data(data)))
        }
        Err(_) => None,
    });

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn resolve_permission(
    State(state): State<AppState>,
    Path((id, perm_id)): Path<(String, String)>,
    Json(req): Json<ResolvePermissionRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    session
        .client
        .resolve_permission(&perm_id, req.option_id, req.cancelled)
        .await
        .map_err(|e| api_error(StatusCode::NOT_FOUND, e))?;
    Ok(Json(json!({ "status": "resolved", "perm_id": perm_id })))
}

async fn repo_statuses(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<RepoStatus>>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    Ok(Json(collect_repo_statuses(&session.repos).await))
}

async fn get_session_or_404(
    state: &AppState,
    id: &str,
) -> Result<Arc<AgentSession>, (StatusCode, Json<Value>)> {
    state
        .sessions
        .read()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, format!("session '{id}' not found")))
}

async fn session_summary(s: &AgentSession) -> SessionSummary {
    SessionSummary {
        id: s.id.clone(),
        agent: s.agent_id.clone(),
        acp_session_id: s.acp_session_id.clone(),
        cwd: s.cwd.clone(),
        repos: s.repos.clone(),
        permission_mode: s.permission_mode,
        pending_permissions: s.client.pending_permissions().await,
    }
}

fn api_error(status: StatusCode, message: String) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message })))
}
