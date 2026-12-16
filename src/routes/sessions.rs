use crate::acp::{AcpClient, PendingPermissionInfo, SessionEvent};
use crate::config::{PermissionMode, resolve_agent_in_map};
use crate::repos::{ClonedRepo, RepoSpec, RepoStatus, collect_repo_statuses, prepare_workspace};
use crate::state::{AgentSession, AppState, api_error};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures::stream::Stream;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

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

pub async fn create_session(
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

    Ok((StatusCode::CREATED, Json(session_summary(&session).await)))
}

pub async fn list_sessions(State(state): State<AppState>) -> Json<Vec<SessionSummary>> {
    let sessions: Vec<Arc<AgentSession>> =
        state.sessions.read().await.values().cloned().collect();
    let mut out = Vec::with_capacity(sessions.len());
    for s in sessions {
        out.push(session_summary(&s).await);
    }
    Json(out)
}

pub async fn get_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionSummary>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    Ok(Json(session_summary(&session).await))
}

pub async fn delete_session(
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

pub async fn send_prompt(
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

pub async fn cancel_prompt(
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

pub async fn get_session_history(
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

pub async fn stream_events(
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

pub async fn resolve_permission(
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

pub async fn repo_statuses(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<RepoStatus>>, (StatusCode, Json<Value>)> {
    let session = get_session_or_404(&state, &id).await?;
    Ok(Json(collect_repo_statuses(&session.repos).await))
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
