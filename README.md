# ACP REST Platform

A minimal, self-hostable, pure-Rust REST + SSE gateway and Astryx React Chat UI for **Agent Client Protocol (ACP)** coding agents with multi-repo (GitHub & Bitbucket) workspace support.

## Supported ACP Agents

| Agent ID | CLI / Adapter | Command |
|---|---|---|
| `agy` | Antigravity CLI | `agy acp` |
| `codex` (`gcodex`) | OpenAI Codex CLI | `npx -y @agentclientprotocol/codex-acp` |
| `claude` | Claude Code | `npx -y @agentclientprotocol/claude-agent-acp` |
| `gemini` | Gemini CLI | `gemini --acp` |
| `opencode` | OpenCode | `opencode acp` |
| `goose` | Goose | `goose acp` |

Custom agents can be added via `AGENTS_CONFIG` (`agents.json`) or dynamically at runtime via `POST /agents`.

## Quick Start (Docker Compose)

1. Copy the environment template and fill in any tokens/keys you need:
   ```bash
   cp .env.example .env
   ```
2. Start the platform (includes `agy`, `codex-acp`, `claude-agent-acp`, `gemini`, `opencode`, and persistent auth/workspace volumes):
   ```bash
   docker compose up -d
   ```
3. Open **http://localhost:3000** for the built-in **Astryx Chat UI**.

To install extra CLIs at Docker build time:
```bash
docker build --build-arg CUSTOM_INSTALL_CMD="npm install -g <your-cli>" -t acp-rest-platform .
```

## Run Locally (Rust + Node)

```bash
# Optional: rebuild the single-file Astryx React UI into static/index.html
cd ui && npm install && npm run build && cd ..

cargo run --release
```

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `BIND_ADDR` | `0.0.0.0:3000` | HTTP listen address |
| `API_KEY` | *(unset)* | Optional Bearer token for all routes except `/` and `/health` |
| `WORKSPACES_DIR` | `./workspaces` | Root directory for cloned multi-repo session workspaces |
| `DEFAULT_PERMISSION_MODE` | `auto_approve` | `auto_approve` or `interactive` |
| `AGENTS_CONFIG` | *(unset)* | Optional path to a JSON array of custom `AgentSpec` entries |
| `GITHUB_TOKEN` / `GH_TOKEN` | *(unset)* | Token for cloning private GitHub repositories |
| `BITBUCKET_TOKEN` | *(unset)* | Token for cloning private Bitbucket repositories |
| `BITBUCKET_USER` + `BITBUCKET_APP_PASSWORD` | *(unset)* | Alternative Bitbucket app password credentials |

## REST & SSE API

### Agents & Login
- `GET /agents` — List registered agents
- `GET /agents/{id}` — Get a single agent definition
- `POST /agents` — Register a custom agent at runtime
- `PUT /agents/{id}` — Update/upsert an agent definition
- `DELETE /agents/{id}` — Remove an agent
- `POST /agents/{id}/login` — Start an interactive/OAuth login command and return OAuth URLs
- `GET /agents/logins/{login_id}` — Poll login status (`pending` / `completed` / `failed`)
- `POST /agents/logins/{login_id}/input` — Submit an authorization code or callback URL to a pending login

### Sessions, Multi-Repo, Turns & History
- `POST /sessions` — Create a session (optionally cloning multiple GitHub/Bitbucket repos into the session workspace)
- `GET /sessions` — List active sessions
- `GET /sessions/{id}` — Get session details and pending permissions
- `DELETE /sessions/{id}` — Async (`202 Accepted`) teardown: sends `session/close`, kills subprocess, deletes owned workspace, and cleans per-session Antigravity data (preserving OAuth tokens)
- `POST /sessions/{id}/prompt` — Send a prompt (`async: true` returns `202 Accepted`; otherwise waits for turn completion)
- `POST /sessions/{id}/cancel` — Cancel the active turn (`session/cancel`)
- `GET /sessions/{id}/history` — Retrieve all recorded session events (`user_prompt`, `notification`, `permission_requested`, `turn_completed`, etc.)
- `GET /sessions/{id}/events` — SSE stream of live session events
- `POST /sessions/{id}/permissions/{perm_id}` — Resolve a pending permission when `permission_mode` is `interactive`
- `GET /sessions/{id}/repos/status` — `git status` and current branch across all cloned repos in the session

## Example: Multi-Repo Session (GitHub + Bitbucket)

```bash
curl -s -X POST http://localhost:3000/sessions \
  -H "Content-Type: application/json" \
  -d '{
    "agent": "agy",
    "permission_mode": "auto_approve",
    "repos": [
      { "provider": "github", "repo": "owner/frontend", "branch": "main", "dir": "web" },
      { "provider": "bitbucket", "repo": "workspace/backend", "dir": "api" }
    ]
  }'
```

## Tested E2E

The following flows have been verified:

- **Rust Unit Tests (`cargo test`)**: Agent alias resolution (`gcodex` $\rightarrow$ `codex`), GitHub/Bitbucket URL & token generation, path traversal rejection on repo directories, and ACP `allow_always` / `allow_once` permission selection.
- **Host CLI (`codex` / `gcodex`)**: End-to-end session creation (`initialize` + `session/new`), prompt execution (`stopReason: end_turn`), and session teardown against `@agentclientprotocol/codex-acp`.
- **Docker Image (`acp-rest-platform:latest`)**: Multi-stage build with Node 22 and pre-installed `agy`, `codex-acp`, `claude-agent-acp`, `gemini`, and `opencode` binaries verified in `PATH`.
- **Docker E2E (REST + Multi-Repo + `agy` + History + Async Cleanup)**:
  - Astryx React 19 UI (`GET /`) and health check (`GET /health`)
  - Bearer `API_KEY` enforcement (`401 Unauthorized` without token, `200 OK` with token)
  - Full `/agents` CRUD (`GET`, `POST`, `PUT`, `DELETE`) and interactive `agy` Google OAuth login (`POST /agents/agy/login` + `POST /agents/logins/{login_id}/input`)
  - Multi-repo GitHub cloning (`octocat/Hello-World`, `octocat/Spoon-Knife`) and `GET /sessions/{id}/repos/status`
  - `agy` tool execution (`ls -la`) with `auto_approve` permission handling (`stopReason: end_turn`)
  - Session event recording & replay via `GET /sessions/{id}/history`
  - Asynchronous `DELETE /sessions/{id}` (`202 Accepted`) cleaning up the subprocess, workspace directory, and per-session Antigravity data while preserving OAuth login tokens

