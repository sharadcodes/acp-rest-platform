<div align="center">

# ACP REST Platform

**A minimal, self-hostable, pure-Rust REST + SSE gateway and Astryx React Chat UI for Agent Client Protocol (ACP) coding agents.**

[![CI](https://github.com/sharadcodes/acp-rest-platform/actions/workflows/ci.yml/badge.svg)](https://github.com/sharadcodes/acp-rest-platform/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)
![UI](https://img.shields.io/badge/UI-React%2019%20%2B%20Astryx-blueviolet.svg)
![Docker](https://img.shields.io/badge/Docker-Ready-2496ED.svg)

</div>

---

## Highlights

- **Pure-Rust Gateway**: Single binary built with `axum`, `tokio`, and `serde_json` speaking JSON-RPC 2.0 over `stdio`.
- **Astryx React 19 Chat UI**: Built-in single-file web interface (`GET /`) using `@astryxdesign/core` (`ChatLayout`, `ChatMessageList`, `ChatMessage`, `ChatToolCalls`, `ChatComposer`, `Markdown`).
- **Multi-Repo Workspaces**: Clone multiple **GitHub** and **Bitbucket** repositories side-by-side into a single session workspace (`cwd`).
- **Real-Time Streaming & Permissions**: Live Server-Sent Events (`GET /sessions/{id}/events`), session event history (`GET /sessions/{id}/history`), and `auto_approve` or `interactive` permission policies.
- **HTTP OAuth Login & Custom Agents**: Trigger CLI logins over HTTP (`POST /agents/{id}/login`), or register custom ACP CLIs at startup (`AGENTS_CONFIG`) or runtime (`POST /agents`).

---

## Architecture

```mermaid
flowchart LR
    UI["Astryx React UI / REST Client"] -->|"HTTP + SSE"| API["Rust Gateway (Axum)"]
    API -->|"git clone (GitHub / Bitbucket)"| WS["Session Workspace (/data/workspaces)"]
    API -->|"JSON-RPC 2.0 (stdio)"| AG["ACP Agent (agy / codex / claude / opencode)"]
```

---

## Supported ACP Agents

| Agent ID | CLI / Adapter | Command | Login Support |
|---|---|---|---|
| `agy` | Antigravity CLI | `agy acp` | `agy acp --login` or `GEMINI_API_KEY` |
| `codex` | OpenAI Codex CLI | `npx -y @agentclientprotocol/codex-acp` | `codex login --device-auth` or `OPENAI_API_KEY` |
| `claude` | Claude Code | `npx -y @agentclientprotocol/claude-agent-acp` | `claude auth login` or `ANTHROPIC_API_KEY` |
| `opencode` | OpenCode | `opencode acp` | `opencode auth login` or provider env keys |

> Add custom agents via `AGENTS_CONFIG` (`agents.json`) or dynamically at runtime with `POST /agents`.

---

## Quick Start

### Docker Compose (Recommended)

1. Copy the environment template and configure any tokens/keys you need:
   ```bash
   cp .env.example .env
   ```
2. Start the platform (includes `agy`, `codex-acp`, `claude-agent-acp`, `opencode`, and persistent auth/workspace volumes):
   ```bash
   docker compose up -d
   ```
3. Open **[http://localhost:3000](http://localhost:3000)** for the built-in **Astryx Chat UI**.

To install extra CLIs at Docker build time:
```bash
docker build --build-arg CUSTOM_INSTALL_CMD="npm install -g <your-cli>" -t acp-rest-platform .
```

### Run Locally (Rust + Node)

```bash
# Optional: rebuild the single-file Astryx React UI into static/index.html
cd ui && npm ci && npm run build && cd ..

cargo run --release
```

---

## Configuration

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

---

## REST & SSE API

### Agents & OAuth Login

| Method | Endpoint | Description |
|---|---|---|
| `GET` | `/agents` | List registered agents |
| `GET` | `/agents/{id}` | Get a single agent definition |
| `POST` | `/agents` | Register a custom agent at runtime |
| `PUT` | `/agents/{id}` | Update or upsert an agent definition |
| `DELETE` | `/agents/{id}` | Remove an agent |
| `POST` | `/agents/{id}/login` | Start an interactive/OAuth login and return OAuth URLs |
| `GET` | `/agents/logins/{login_id}` | Poll login status (`pending` / `completed` / `failed`) |
| `POST` | `/agents/logins/{login_id}/input` | Submit an authorization code or callback URL to a pending login |

### Sessions, Multi-Repo, Turns & History

| Method | Endpoint | Description |
|---|---|---|
| `POST` | `/sessions` | Create a session (optionally cloning multiple GitHub/Bitbucket repos) |
| `GET` | `/sessions` | List active sessions |
| `GET` | `/sessions/{id}` | Get session details and pending permissions |
| `DELETE` | `/sessions/{id}` | Async (`202 Accepted`) teardown: `session/close`, kill subprocess, remove workspace & per-session `agy` data |
| `POST` | `/sessions/{id}/prompt` | Send a prompt (`async: true` returns `202 Accepted`; otherwise waits for turn completion) |
| `POST` | `/sessions/{id}/cancel` | Cancel the active turn (`session/cancel`) |
| `GET` | `/sessions/{id}/history` | Retrieve all recorded session events |
| `GET` | `/sessions/{id}/events` | SSE stream of live session events |
| `POST` | `/sessions/{id}/permissions/{perm_id}` | Resolve a pending permission (`interactive` mode) |
| `GET` | `/sessions/{id}/repos/status` | `git status` and current branch across all cloned repos |

<details>
<summary><strong>Example: Multi-Repo Session (GitHub + Bitbucket)</strong></summary>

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

</details>

---

## Tested vs. Untested Matrix

### Agents

| Agent | In Docker Image | Tested | Untested |
|---|---|---|---|
| `agy` | Yes (`/root/.local/bin/agy`) | OAuth login (`POST /agents/agy/login` + code submit), `initialize`, `session/new`, multi-repo GitHub clone, `session/prompt`, `auto_approve` tool call (`ls -la`), `/sessions/{id}/history`, async `DELETE /sessions/{id}` | `interactive` permission approval flow, Bitbucket private clone, `session/cancel` mid-turn |
| `codex` | Yes (`/usr/local/bin/codex-acp`) | Host E2E (`initialize`, `session/new`, `session/prompt` $\rightarrow$ `end_turn`, `DELETE /sessions/{id}`) | Live run inside Docker container, `POST /agents/codex/login`, tool calls & interactive permissions |
| `claude` | Yes (`/usr/local/bin/claude-agent-acp`) | Binary installed in image, listed in `GET /agents` | Live session creation, `claude auth login` / `ANTHROPIC_API_KEY`, prompt execution, tool calls |
| `opencode` | Yes (`/usr/local/bin/opencode`) | Binary installed in image, listed in `GET /agents` | Live session creation (`opencode acp`), `opencode auth login`, prompt execution, tool calls |

### Platform & UI

- **Verified**: `cargo test` (4 unit tests), Astryx React 19 UI build (`npx tsc --noEmit && npm run build`), `GET /`, `GET /health`, `API_KEY` bearer auth (`401`/`200`), full `/agents` CRUD (`GET`/`POST`/`PUT`/`DELETE`), multi-repo GitHub cloning (`octocat/Hello-World`, `octocat/Spoon-Knife`), `GET /sessions/{id}/repos/status`, `GET /sessions/{id}/history`, async `DELETE /sessions/{id}` (`202 Accepted`).
- **Untested**: Private Bitbucket cloning with `BITBUCKET_TOKEN` / `BITBUCKET_APP_PASSWORD`, custom `AGENTS_CONFIG` file loading in production, and `CUSTOM_INSTALL_CMD` Docker build arg.

---

## Contributing & License

Contributions are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md).  
Licensed under the [MIT License](LICENSE).
