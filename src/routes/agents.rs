use crate::config::{AgentSpec, resolve_agent_in_map};
use crate::state::{AppState, LoginRun, LoginRunState, LoginStatus, api_error};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc};
use uuid::Uuid;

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

#[derive(Deserialize)]
pub struct LoginInputRequest {
    pub input: String,
}

pub async fn list_agents(State(state): State<AppState>) -> Json<Vec<AgentSpec>> {
    let mut agents: Vec<AgentSpec> = state.agents.read().await.values().cloned().collect();
    agents.sort_by(|a, b| a.id.cmp(&b.id));
    Json(agents)
}

pub async fn get_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AgentSpec>, (StatusCode, Json<Value>)> {
    let agents = state.agents.read().await;
    let spec = resolve_agent_in_map(&agents, &id)
        .cloned()
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, format!("agent '{id}' not found")))?;
    Ok(Json(spec))
}

pub async fn register_agent(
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

pub async fn update_agent(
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

pub async fn delete_agent(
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

pub async fn start_agent_login(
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
    let mut cmd = Command::new(cmd_name);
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
    let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<String>();
    if let Some(mut stdin) = child_stdin {
        tokio::spawn(async move {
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
        state: Mutex::new(LoginRunState {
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

pub async fn get_login_status(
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

pub async fn send_login_input(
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

fn spawn_line_reader<R: AsyncRead + Unpin + Send + 'static>(reader: R, run: Arc<LoginRun>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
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
            let trimmed = token.trim_matches(|c: char| {
                matches!(c, '"' | '\'' | '(' | ')' | ',' | '.' | '<' | '>')
            });
            if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
                Some(trimmed.to_string())
            } else {
                None
            }
        })
        .collect()
}
