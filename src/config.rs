use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Permission handling policy for ACP `session/request_permission` callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Automatically select the first allow option without blocking.
    #[default]
    AutoApprove,
    /// Hold the request and emit a `permission_requested` SSE event until resolved via HTTP.
    Interactive,
}

/// Definition of how to launch an ACP-compatible agent subprocess.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSpec {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// Optional command for interactive/device OAuth login (defaults to `command`).
    #[serde(default)]
    pub login_command: Option<String>,
    /// Arguments for the login command (e.g. `["acp", "--login"]`).
    #[serde(default)]
    pub login_args: Vec<String>,
}

/// Git hosting credentials loaded from environment variables for self-hosted multi-repo cloning.
#[derive(Debug, Clone, Default)]
pub struct GitCredentials {
    pub github_token: Option<String>,
    pub bitbucket_token: Option<String>,
    pub bitbucket_user: Option<String>,
    pub bitbucket_app_password: Option<String>,
}

/// Global server configuration loaded from environment variables and optional `agents.json`.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bind_addr: String,
    pub api_key: Option<String>,
    pub workspaces_dir: PathBuf,
    pub default_permission_mode: PermissionMode,
    pub agents: HashMap<String, AgentSpec>,
    pub git_credentials: GitCredentials,
}

impl AppConfig {
    /// Load configuration from environment variables and an optional JSON agent registry file.
    pub fn load() -> Result<Self, String> {
        let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:3000".to_string());
        let api_key = std::env::var("API_KEY").ok().filter(|s| !s.trim().is_empty());
        let workspaces_dir = std::env::var("WORKSPACES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("./workspaces"));

        let default_permission_mode = match std::env::var("DEFAULT_PERMISSION_MODE")
            .unwrap_or_else(|_| "auto_approve".to_string())
            .as_str()
        {
            "interactive" => PermissionMode::Interactive,
            _ => PermissionMode::AutoApprove,
        };

        let mut agents = default_agents();
        if let Ok(path) = std::env::var("AGENTS_CONFIG") {
            let raw = std::fs::read_to_string(&path)
                .map_err(|e| format!("failed to read AGENTS_CONFIG '{path}': {e}"))?;
            let custom: Vec<AgentSpec> = serde_json::from_str(&raw)
                .map_err(|e| format!("failed to parse AGENTS_CONFIG '{path}': {e}"))?;
            for agent in custom {
                agents.insert(agent.id.clone(), agent);
            }
        }

        let git_credentials = GitCredentials {
            github_token: non_empty_env("GITHUB_TOKEN").or_else(|| non_empty_env("GH_TOKEN")),
            bitbucket_token: non_empty_env("BITBUCKET_TOKEN"),
            bitbucket_user: non_empty_env("BITBUCKET_USER"),
            bitbucket_app_password: non_empty_env("BITBUCKET_APP_PASSWORD"),
        };

        Ok(Self {
            bind_addr,
            api_key,
            workspaces_dir,
            default_permission_mode,
            agents,
            git_credentials,
        })
    }

    /// Resolve an agent by ID, supporting `gcodex` as an alias for `codex` if not overridden.
    #[allow(dead_code)]
    pub fn resolve_agent(&self, id: &str) -> Option<&AgentSpec> {
        resolve_agent_in_map(&self.agents, id)
    }
}

/// Resolve an agent by ID in an agent map, supporting `gcodex` as an alias for `codex`.
pub fn resolve_agent_in_map<'a>(
    agents: &'a HashMap<String, AgentSpec>,
    id: &str,
) -> Option<&'a AgentSpec> {
    agents
        .get(id)
        .or_else(|| (id == "gcodex").then(|| agents.get("codex")).flatten())
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.trim().is_empty())
}

fn default_agents() -> HashMap<String, AgentSpec> {
    let mut map = HashMap::new();
    let npx = if cfg!(windows) { "npx.cmd" } else { "npx" };
    let codex_cmd = if cfg!(windows) { "codex.cmd" } else { "codex" };

    map.insert(
        "agy".to_string(),
        AgentSpec {
            id: "agy".to_string(),
            name: "Antigravity CLI".to_string(),
            command: "agy".to_string(),
            args: vec!["acp".to_string()],
            env: HashMap::new(),
            login_command: None,
            login_args: vec!["acp".to_string(), "--login".to_string()],
        },
    );

    map.insert(
        "codex".to_string(),
        AgentSpec {
            id: "codex".to_string(),
            name: "OpenAI Codex CLI (codex-acp)".to_string(),
            command: npx.to_string(),
            args: vec!["-y".to_string(), "@agentclientprotocol/codex-acp".to_string()],
            env: HashMap::new(),
            login_command: Some(codex_cmd.to_string()),
            login_args: vec!["login".to_string(), "--device-auth".to_string()],
        },
    );

    map.insert(
        "claude".to_string(),
        AgentSpec {
            id: "claude".to_string(),
            name: "Claude Code (claude-agent-acp)".to_string(),
            command: npx.to_string(),
            args: vec![
                "-y".to_string(),
                "@agentclientprotocol/claude-agent-acp".to_string(),
            ],
            env: HashMap::new(),
            login_command: Some("claude".to_string()),
            login_args: vec!["auth".to_string(), "login".to_string()],
        },
    );

    map.insert(
        "gemini".to_string(),
        AgentSpec {
            id: "gemini".to_string(),
            name: "Gemini CLI".to_string(),
            command: "gemini".to_string(),
            args: vec!["--acp".to_string()],
            env: HashMap::new(),
            login_command: None,
            login_args: Vec::new(),
        },
    );

    map.insert(
        "opencode".to_string(),
        AgentSpec {
            id: "opencode".to_string(),
            name: "OpenCode".to_string(),
            command: "opencode".to_string(),
            args: vec!["acp".to_string()],
            env: HashMap::new(),
            login_command: None,
            login_args: vec!["auth".to_string(), "login".to_string()],
        },
    );

    map.insert(
        "goose".to_string(),
        AgentSpec {
            id: "goose".to_string(),
            name: "Goose".to_string(),
            command: "goose".to_string(),
            args: vec!["acp".to_string()],
            env: HashMap::new(),
            login_command: None,
            login_args: vec!["configure".to_string()],
        },
    );

    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_gcodex_alias() {
        let cfg = AppConfig {
            bind_addr: "127.0.0.1:3000".into(),
            api_key: None,
            workspaces_dir: PathBuf::from("./workspaces"),
            default_permission_mode: PermissionMode::AutoApprove,
            agents: default_agents(),
            git_credentials: GitCredentials::default(),
        };
        assert_eq!(cfg.resolve_agent("gcodex").map(|a| a.id.as_str()), Some("codex"));
        assert_eq!(cfg.resolve_agent("agy").map(|a| a.id.as_str()), Some("agy"));
        assert_eq!(cfg.resolve_agent("claude").map(|a| a.id.as_str()), Some("claude"));
    }
}

