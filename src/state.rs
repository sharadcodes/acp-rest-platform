use crate::acp::AcpClient;
use crate::config::{AgentSpec, AppConfig, PermissionMode};
use crate::repos::ClonedRepo;
use axum::Json;
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, mpsc};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub agents: Arc<RwLock<HashMap<String, AgentSpec>>>,
    pub sessions: Arc<RwLock<HashMap<String, Arc<AgentSession>>>>,
    pub logins: Arc<RwLock<HashMap<String, Arc<LoginRun>>>>,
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
    pub stdin_tx: mpsc::UnboundedSender<String>,
    pub state: Mutex<LoginRunState>,
}

pub struct LoginRunState {
    pub status: LoginStatus,
    pub output: String,
    pub exit_code: Option<i32>,
}

pub fn api_error(status: StatusCode, message: String) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message })))
}
