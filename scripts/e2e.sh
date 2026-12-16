#!/usr/bin/env bash
set -euo pipefail

BIN="${ACP_BIN:-./target/release/acp-rest-platform}"
PORT="${ACP_PORT:-3459}"
BASE_URL="http://127.0.0.1:${PORT}"
API_KEY="ci-e2e-secret"
TMP_DIR="$(mktemp -d)"

cleanup() {
  if [[ -n "${SERVER_PID:-}" ]]; then
    kill "${SERVER_PID}" 2>/dev/null || true
    wait "${SERVER_PID}" 2>/dev/null || true
  fi
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

# 1. Create two local bare git repositories for offline multi-repo clone testing
for name in repo-a repo-b; do
  mkdir -p "${TMP_DIR}/src-${name}"
  git -C "${TMP_DIR}/src-${name}" init -q -b main
  git -C "${TMP_DIR}/src-${name}" config user.email "ci@example.com"
  git -C "${TMP_DIR}/src-${name}" config user.name "CI"
  echo "# ${name}" > "${TMP_DIR}/src-${name}/README.md"
  git -C "${TMP_DIR}/src-${name}" add README.md
  git -C "${TMP_DIR}/src-${name}" commit -q -m "init ${name}"
  git clone -q --bare "${TMP_DIR}/src-${name}" "${TMP_DIR}/${name}.git"
done

# 2. Write a mock ACP stdio agent (Node.js) that exercises initialize, session/new,
#    session/request_permission, session/update, session/prompt, and session/close.
cat > "${TMP_DIR}/mock-acp.js" <<'EOF'
const rl = require("readline").createInterface({ input: process.stdin });
let pendingTurn = null;

rl.on("line", (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);

  // Response from client (e.g. session/request_permission)
  if (msg.id !== undefined && !msg.method) {
    if (pendingTurn && msg.id === pendingTurn.permReqId) {
      const outcome = msg.result?.outcome?.outcome || "unknown";
      console.log(JSON.stringify({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "mock-acp-1",
          update: {
            sessionUpdate: "agent_message_chunk",
            content: { type: "text", text: `Permission outcome: ${outcome}` }
          }
        }
      }));
      console.log(JSON.stringify({
        jsonrpc: "2.0",
        id: pendingTurn.promptId,
        result: { stopReason: "end_turn" }
      }));
      pendingTurn = null;
    }
    return;
  }

  if (msg.method === "initialize") {
    console.log(JSON.stringify({
      jsonrpc: "2.0",
      id: msg.id,
      result: { protocolVersion: 1, agentInfo: { name: "mock-acp" } }
    }));
  } else if (msg.method === "session/new") {
    console.log(JSON.stringify({
      jsonrpc: "2.0",
      id: msg.id,
      result: { sessionId: "mock-acp-1" }
    }));
  } else if (msg.method === "session/prompt") {
    pendingTurn = { promptId: msg.id, permReqId: 9001 };
    console.log(JSON.stringify({
      jsonrpc: "2.0",
      id: 9001,
      method: "session/request_permission",
      params: {
        sessionId: "mock-acp-1",
        toolCall: { title: "Check workspace" },
        options: [
          { optionId: "allow-once", kind: "allow_once", name: "Allow once" },
          { optionId: "reject-once", kind: "reject_once", name: "Reject" }
        ]
      }
    }));
  } else if (msg.method === "session/close") {
    console.log(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: {} }));
  }
});
EOF

# 3. Start the server
BIND_ADDR="127.0.0.1:${PORT}" \
API_KEY="${API_KEY}" \
WORKSPACES_DIR="${TMP_DIR}/workspaces" \
  "${BIN}" > "${TMP_DIR}/server.log" 2>&1 &
SERVER_PID=$!

for _ in $(seq 1 30); do
  if curl -fsS "${BASE_URL}/health" >/dev/null 2>&1; then
    break
  fi
  sleep 0.2
done

AUTH=(-H "Authorization: Bearer ${API_KEY}")
JSON=(-H "Content-Type: application/json")

# 4. Verify UI, health, and API_KEY enforcement
test "$(curl -s -o /dev/null -w '%{http_code}' "${BASE_URL}/")" = "200"
test "$(curl -s -o /dev/null -w '%{http_code}' "${BASE_URL}/agents")" = "401"
echo "[e2e] UI & auth checks passed"

# 5. Agents CRUD
curl -fsS "${AUTH[@]}" "${JSON[@]}" -X POST "${BASE_URL}/agents" \
  -d "{\"id\":\"mock\",\"name\":\"Mock ACP\",\"command\":\"node\",\"args\":[\"${TMP_DIR}/mock-acp.js\"]}" >/dev/null
curl -fsS "${AUTH[@]}" "${BASE_URL}/agents/mock" | grep -q '"mock"'
curl -fsS "${AUTH[@]}" "${JSON[@]}" -X PUT "${BASE_URL}/agents/mock" \
  -d "{\"id\":\"mock\",\"name\":\"Mock ACP Updated\",\"command\":\"node\",\"args\":[\"${TMP_DIR}/mock-acp.js\"]}" | grep -q 'Mock ACP Updated'
echo "[e2e] Agent CRUD passed"

# 6. Multi-repo session (auto_approve) + prompt + history + async delete
SESS_JSON=$(curl -fsS "${AUTH[@]}" "${JSON[@]}" -X POST "${BASE_URL}/sessions" -d "{
  \"agent\": \"mock\",
  \"permission_mode\": \"auto_approve\",
  \"repos\": [
    {\"provider\": \"github\", \"repo\": \"file://${TMP_DIR}/repo-a.git\", \"dir\": \"a\"},
    {\"provider\": \"bitbucket\", \"repo\": \"file://${TMP_DIR}/repo-b.git\", \"dir\": \"b\"}
  ]
}")
SESS_ID=$(node -e "console.log(JSON.parse(process.argv[1]).id)" "${SESS_JSON}")

curl -fsS "${AUTH[@]}" "${BASE_URL}/sessions/${SESS_ID}/repos/status" | grep -q '"branch":"main"'
curl -fsS "${AUTH[@]}" "${JSON[@]}" -X POST "${BASE_URL}/sessions/${SESS_ID}/prompt" \
  -d '{"prompt":"test auto_approve"}' | grep -q '"stopReason":"end_turn"'

HIST=$(curl -fsS "${AUTH[@]}" "${BASE_URL}/sessions/${SESS_ID}/history")
echo "${HIST}" | grep -q 'Permission outcome: selected'
echo "${HIST}" | grep -q '"type":"user_prompt"'
echo "[e2e] Multi-repo + auto_approve + history passed"

DEL_CODE=$(curl -s -o /dev/null -w '%{http_code}' "${AUTH[@]}" -X DELETE "${BASE_URL}/sessions/${SESS_ID}")
test "${DEL_CODE}" = "202"
sleep 0.5
test ! -d "${TMP_DIR}/workspaces/${SESS_ID}"
echo "[e2e] Async delete + workspace cleanup passed"

# 7. Interactive permission flow
SESS2_JSON=$(curl -fsS "${AUTH[@]}" "${JSON[@]}" -X POST "${BASE_URL}/sessions" \
  -d '{"agent":"mock","permission_mode":"interactive"}')
SESS2_ID=$(node -e "console.log(JSON.parse(process.argv[1]).id)" "${SESS2_JSON}")

curl -fsS "${AUTH[@]}" "${JSON[@]}" -X POST "${BASE_URL}/sessions/${SESS2_ID}/prompt" \
  -d '{"prompt":"test interactive","async":true}' >/dev/null

PERM_ID=""
for _ in $(seq 1 20); do
  S2_STATE=$(curl -fsS "${AUTH[@]}" "${BASE_URL}/sessions/${SESS2_ID}")
  PERM_ID=$(node -e "const d=JSON.parse(process.argv[1]); console.log(d.pending_permissions?.[0]?.perm_id || '')" "${S2_STATE}")
  if [[ -n "${PERM_ID}" ]]; then break; fi
  sleep 0.1
done
test -n "${PERM_ID}"

curl -fsS "${AUTH[@]}" "${JSON[@]}" -X POST "${BASE_URL}/sessions/${SESS2_ID}/permissions/${PERM_ID}" \
  -d '{"option_id":"allow-once","cancelled":false}' >/dev/null
sleep 0.3
curl -fsS "${AUTH[@]}" "${BASE_URL}/sessions/${SESS2_ID}/history" | grep -q 'Permission outcome: selected'
curl -fsS "${AUTH[@]}" -X DELETE "${BASE_URL}/sessions/${SESS2_ID}" >/dev/null
echo "[e2e] Interactive permission flow passed"

curl -fsS "${AUTH[@]}" -X DELETE "${BASE_URL}/agents/mock" >/dev/null
echo "[e2e] ALL E2E CHECKS PASSED"
