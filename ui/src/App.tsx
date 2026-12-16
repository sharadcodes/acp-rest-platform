import { useEffect, useRef, useState } from "react";
import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import {
  ChatComposer,
  ChatLayout,
  ChatMessage,
  ChatMessageBubble,
  ChatMessageList,
  ChatSystemMessage,
  ChatToolCalls,
  type ChatToolCallItem,
  type ChatToolCallStatus,
} from "@astryxdesign/core/Chat";
import { EmptyState } from "@astryxdesign/core/EmptyState";
import { HStack, VStack } from "@astryxdesign/core/Layout";
import { Markdown } from "@astryxdesign/core/Markdown";
import { Selector } from "@astryxdesign/core/Selector";
import { Heading, Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";

interface AgentSpec {
  id: string;
  name: string;
}

interface SessionSummary {
  id: string;
  agent: string;
  acp_session_id: string;
  cwd: string;
  repos: Array<{ provider: string; repo: string }>;
  permission_mode: string;
}

interface RepoRow {
  key: number;
  provider: "github" | "bitbucket";
  repo: string;
  branch: string;
  dir: string;
}

interface LoginState {
  login_id: string;
  agent: string;
  status: "pending" | "completed" | "failed";
  urls: string[];
  output: string;
}

interface PermissionRequest {
  perm_id: string;
  params: {
    toolCall?: unknown;
    options?: Array<{ optionId: string; name?: string }>;
  };
}

type ChatEntry =
  | { id: string; kind: "user"; text: string }
  | { id: string; kind: "assistant"; text: string; toolCalls: ChatToolCallItem[] }
  | { id: string; kind: "system"; label: string; divider?: boolean };

function mapToolStatus(status?: string): ChatToolCallStatus {
  switch (status) {
    case "completed":
      return "complete";
    case "failed":
      return "error";
    case "pending":
      return "pending";
    default:
      return "running";
  }
}

export default function App() {
  const [apiKey, setApiKey] = useState("");
  const [agents, setAgents] = useState<AgentSpec[]>([]);
  const [selectedAgent, setSelectedAgent] = useState("agy");
  const [permMode, setPermMode] = useState("auto_approve");
  const [loginState, setLoginState] = useState<LoginState | null>(null);
  const [loginCode, setLoginCode] = useState("");
  const [repos, setRepos] = useState<RepoRow[]>([]);
  const [activeSessions, setActiveSessions] = useState<SessionSummary[]>([]);
  const [sessionId, setSessionId] = useState<string | null>(null);
  const [prompt, setPrompt] = useState("");
  const [entries, setEntries] = useState<ChatEntry[]>([]);
  const [rawEvents, setRawEvents] = useState<unknown[]>([]);
  const [showRaw, setShowRaw] = useState(false);
  const [pendingPerm, setPendingPerm] = useState<PermissionRequest | null>(null);
  const [busy, setBusy] = useState(false);
  const [isStreaming, setIsStreaming] = useState(false);

  const evtSourceRef = useRef<EventSource | null>(null);
  const nextRepoKey = useRef(1);
  const entrySeq = useRef(1);

  const nextId = () => `entry-${entrySeq.current++}`;

  const authHeaders = (): Record<string, string> => {
    const h: Record<string, string> = { "Content-Type": "application/json" };
    if (apiKey.trim()) h["Authorization"] = `Bearer ${apiKey.trim()}`;
    return h;
  };

  const applyEventToEntries = (prev: ChatEntry[], ev: any): ChatEntry[] => {
    if (ev.type === "user_prompt") {
      return [...prev, { id: nextId(), kind: "user", text: ev.prompt }];
    }

    if (ev.type === "notification") {
      const update = ev.params?.update;
      const updateKind = update?.sessionUpdate;

      if (updateKind === "agent_message_chunk" && update?.content?.text) {
        const chunk: string = update.content.text;
        const last = prev[prev.length - 1];
        if (last && last.kind === "assistant") {
          return [...prev.slice(0, -1), { ...last, text: last.text + chunk }];
        }
        return [...prev, { id: nextId(), kind: "assistant", text: chunk, toolCalls: [] }];
      }

      if (updateKind === "tool_call" || updateKind === "tool_call_update") {
        const key = String(update.toolCallId || update.title || nextId());
        const item: ChatToolCallItem = {
          key,
          name: update.name || "tool",
          target: update.title || undefined,
          status: mapToolStatus(update.status),
          errorMessage: update.status === "failed" ? String(update.rawOutput || "failed") : undefined,
        };

        const last = prev[prev.length - 1];
        if (last && last.kind === "assistant") {
          const idx = last.toolCalls.findIndex((t) => t.key === key);
          const nextCalls =
            idx >= 0
              ? last.toolCalls.map((t, i) => (i === idx ? item : t))
              : [...last.toolCalls, item];
          return [...prev.slice(0, -1), { ...last, toolCalls: nextCalls }];
        }
        return [...prev, { id: nextId(), kind: "assistant", text: "", toolCalls: [item] }];
      }

      return prev;
    }

    if (ev.type === "turn_completed") {
      const reason = ev.result?.stopReason || "end_turn";
      const tokens = ev.result?.usage?.totalTokens;
      const label =
        tokens != null
          ? `Turn completed (${reason} • ${tokens} tokens)`
          : `Turn completed (${reason})`;
      return [...prev, { id: nextId(), kind: "system", label }];
    }

    if (ev.type === "error") {
      return [...prev, { id: nextId(), kind: "system", label: `Error: ${ev.message}` }];
    }

    if (ev.type === "agent_exited") {
      return [...prev, { id: nextId(), kind: "system", label: `Agent exited: ${ev.status}` }];
    }

    return prev;
  };

  const loadAgents = async () => {
    try {
      const res = await fetch("/agents", { headers: authHeaders() });
      if (!res.ok) return;
      const list: AgentSpec[] = await res.json();
      setAgents(list);
      if (list.length > 0 && !list.some((a) => a.id === selectedAgent)) {
        setSelectedAgent(list[0].id);
      }
    } catch {
      // ignore
    }
  };

  const loadSessions = async () => {
    try {
      const res = await fetch("/sessions", { headers: authHeaders() });
      if (!res.ok) return;
      setActiveSessions(await res.json());
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    loadAgents();
    loadSessions();
    return () => {
      evtSourceRef.current?.close();
    };
  }, []);

  useEffect(() => {
    if (!loginState || loginState.status !== "pending") return;
    const timer = setInterval(async () => {
      const res = await fetch(`/agents/logins/${loginState.login_id}`, {
        headers: authHeaders(),
      });
      if (!res.ok) return;
      setLoginState(await res.json());
    }, 2000);
    return () => clearInterval(timer);
  }, [loginState?.login_id, loginState?.status]);

  const startLogin = async () => {
    setLoginState({
      login_id: "",
      agent: selectedAgent,
      status: "pending",
      urls: [],
      output: "Starting login...",
    });
    const res = await fetch(`/agents/${selectedAgent}/login`, {
      method: "POST",
      headers: authHeaders(),
      body: "{}",
    });
    const data = await res.json();
    if (!res.ok) {
      setLoginState({
        login_id: "",
        agent: selectedAgent,
        status: "failed",
        urls: [],
        output: data.error || JSON.stringify(data, null, 2),
      });
      return;
    }
    setLoginState(data);
  };

  const submitLoginCode = async () => {
    if (!loginState?.login_id || !loginCode.trim()) return;
    const res = await fetch(`/agents/logins/${loginState.login_id}/input`, {
      method: "POST",
      headers: authHeaders(),
      body: JSON.stringify({ input: loginCode.trim() }),
    });
    if (res.ok) {
      setLoginState(await res.json());
      setLoginCode("");
    }
  };

  const addRepo = () => {
    setRepos((prev) => [
      ...prev,
      { key: nextRepoKey.current++, provider: "github", repo: "", branch: "", dir: "" },
    ]);
  };

  const updateRepo = (key: number, patch: Partial<RepoRow>) => {
    setRepos((prev) => prev.map((r) => (r.key === key ? { ...r, ...patch } : r)));
  };

  const removeRepo = (key: number) => {
    setRepos((prev) => prev.filter((r) => r.key !== key));
  };

  const connectEvents = (sid: string) => {
    evtSourceRef.current?.close();
    const es = new EventSource(`/sessions/${sid}/events`);
    evtSourceRef.current = es;

    const events = [
      "user_prompt",
      "notification",
      "permission_requested",
      "permission_resolved",
      "turn_completed",
      "error",
      "agent_exited",
    ];
    for (const ev of events) {
      es.addEventListener(ev, (e: MessageEvent) => {
        const data = JSON.parse(e.data);
        setRawEvents((prev) => [...prev, data]);
        if (ev === "turn_completed" || ev === "error" || ev === "agent_exited") {
          setIsStreaming(false);
        }
        if (ev === "permission_requested") {
          setPendingPerm(data);
        } else if (ev !== "user_prompt") {
          setEntries((prev) => applyEventToEntries(prev, data));
        }
      });
    }
  };

  const createSession = async () => {
    setBusy(true);
    setEntries([{ id: nextId(), kind: "system", label: "Creating session...", divider: true }]);
    setRawEvents([]);
    try {
      const payload = {
        agent: selectedAgent,
        permission_mode: permMode,
        repos: repos
          .filter((r) => r.repo.trim())
          .map((r) => ({
            provider: r.provider,
            repo: r.repo.trim(),
            branch: r.branch.trim() || null,
            dir: r.dir.trim() || null,
          })),
      };
      const res = await fetch("/sessions", {
        method: "POST",
        headers: authHeaders(),
        body: JSON.stringify(payload),
      });
      const data = await res.json();
      if (!res.ok) {
        setEntries([{ id: nextId(), kind: "system", label: `Error: ${data.error || "failed"}` }]);
        return;
      }
      setSessionId(data.id);
      setEntries([
        {
          id: nextId(),
          kind: "system",
          label: `Session ${data.id.slice(0, 8)} • ${data.agent}`,
          divider: true,
        },
      ]);
      setRawEvents([data]);
      connectEvents(data.id);
      loadSessions();
    } finally {
      setBusy(false);
    }
  };

  const selectSession = async (s: SessionSummary) => {
    setSessionId(s.id);
    setPendingPerm(null);
    setIsStreaming(false);
    setEntries([
      {
        id: nextId(),
        kind: "system",
        label: `Session ${s.id.slice(0, 8)} • ${s.agent}`,
        divider: true,
      },
    ]);
    setRawEvents([]);
    try {
      const res = await fetch(`/sessions/${s.id}/history`, { headers: authHeaders() });
      if (res.ok) {
        const data = await res.json();
        const events: any[] = data.events || [];
        setRawEvents(events);
        setEntries((prev) => events.reduce(applyEventToEntries, prev));
      }
    } catch {
      // ignore
    }
    connectEvents(s.id);
  };

  const deleteSessionById = async (targetId: string) => {
    if (targetId === sessionId) {
      evtSourceRef.current?.close();
      setSessionId(null);
      setPendingPerm(null);
      setIsStreaming(false);
    }
    await fetch(`/sessions/${targetId}`, {
      method: "DELETE",
      headers: authHeaders(),
    });
    setEntries((prev) => [
      ...prev,
      { id: nextId(), kind: "system", label: `Deleted session ${targetId.slice(0, 8)}` },
    ]);
    loadSessions();
  };

  const checkRepoStatus = async () => {
    if (!sessionId) return;
    const res = await fetch(`/sessions/${sessionId}/repos/status`, {
      headers: authHeaders(),
    });
    const data = await res.json();
    const md =
      "```json\n" + JSON.stringify(data, null, 2) + "\n```";
    setEntries((prev) => [
      ...prev,
      { id: nextId(), kind: "assistant", text: md, toolCalls: [] },
    ]);
  };

  const sendPrompt = async (value: string) => {
    const text = value.trim();
    if (!sessionId || !text) return;
    setPrompt("");
    setIsStreaming(true);
    setEntries((prev) => [...prev, { id: nextId(), kind: "user", text }]);
    await fetch(`/sessions/${sessionId}/prompt`, {
      method: "POST",
      headers: authHeaders(),
      body: JSON.stringify({ prompt: text, async: true }),
    });
  };

  const cancelTurn = async () => {
    if (!sessionId) return;
    setIsStreaming(false);
    await fetch(`/sessions/${sessionId}/cancel`, {
      method: "POST",
      headers: authHeaders(),
    });
  };

  const resolvePerm = async (optionId: string | null, cancelled: boolean) => {
    if (!sessionId || !pendingPerm) return;
    await fetch(`/sessions/${sessionId}/permissions/${pendingPerm.perm_id}`, {
      method: "POST",
      headers: authHeaders(),
      body: JSON.stringify({ option_id: optionId, cancelled }),
    });
    setPendingPerm(null);
  };

  return (
    <div style={{ maxWidth: 1024, margin: "0 auto", padding: "24px 16px" }}>
      <VStack gap={4}>
        <HStack justify="between" align="center" wrap="wrap" gap={2}>
          <Heading level={1}>ACP REST Platform</Heading>
          <HStack gap={2} align="center">
            <Badge
              variant={sessionId ? "success" : "neutral"}
              label={sessionId ? `Session: ${sessionId.slice(0, 8)}` : "No active session"}
            />
            <Button
              label={showRaw ? "Chat View" : "Raw JSON"}
              variant="secondary"
              clickAction={() => setShowRaw((v) => !v)}
            />
          </HStack>
        </HStack>

        <Card>
          <VStack gap={3}>
            <HStack gap={2} align="end" wrap="wrap">
              <div style={{ flex: 1, minWidth: 220 }}>
                <TextInput
                  label="API Key (optional Bearer token)"
                  type="password"
                  value={apiKey}
                  onChange={setApiKey}
                  placeholder="Leave blank if API_KEY is unset"
                />
              </div>
              <Button label="Refresh Agents" variant="secondary" clickAction={loadAgents} />
            </HStack>

            <HStack gap={2} align="end" wrap="wrap">
              <div style={{ flex: 1, minWidth: 220 }}>
                <Selector
                  label="Agent"
                  value={selectedAgent}
                  onChange={(val) => setSelectedAgent(String(val))}
                  options={agents.map((a) => ({ value: a.id, label: `${a.id} — ${a.name}` }))}
                />
              </div>
              <div style={{ minWidth: 180 }}>
                <Selector
                  label="Permission Mode"
                  value={permMode}
                  onChange={(val) => setPermMode(String(val))}
                  options={[
                    { value: "auto_approve", label: "auto_approve" },
                    { value: "interactive", label: "interactive" },
                  ]}
                />
              </div>
              <Button label="Login Agent (OAuth)" variant="secondary" clickAction={startLogin} />
            </HStack>

            {loginState && (
              <Card variant="muted">
                <VStack gap={2}>
                  <HStack gap={2} align="center">
                    <Text weight="semibold">Login Status:</Text>
                    <Badge
                      variant={
                        loginState.status === "completed"
                          ? "success"
                          : loginState.status === "failed"
                            ? "error"
                            : "info"
                      }
                      label={loginState.status}
                    />
                  </HStack>
                  {loginState.urls.map((u) => (
                    <a key={u} href={u} target="_blank" rel="noreferrer" style={{ color: "#60a5fa", wordBreak: "break-all" }}>
                      {u}
                    </a>
                  ))}
                  {loginState.status === "pending" && loginState.login_id && (
                    <HStack gap={2} align="end">
                      <div style={{ flex: 1 }}>
                        <TextInput
                          label="Auth Code or Callback URL"
                          placeholder="Paste auth code or callback URL here..."
                          value={loginCode}
                          onChange={setLoginCode}
                        />
                      </div>
                      <Button label="Submit Code" variant="primary" clickAction={submitLoginCode} />
                    </HStack>
                  )}
                  <pre className="terminal-log">{loginState.output}</pre>
                </VStack>
              </Card>
            )}
          </VStack>
        </Card>

        <Card>
          <VStack gap={3}>
            <HStack justify="between" align="center">
              <Heading level={3}>Multi-Repo Workspace (GitHub &amp; Bitbucket)</Heading>
              <Button label="+ Add Repo" variant="secondary" clickAction={addRepo} />
            </HStack>

            {repos.map((r) => (
              <HStack key={r.key} gap={2} align="end" wrap="wrap">
                <div style={{ width: 130 }}>
                  <Selector
                    label="Provider"
                    value={r.provider}
                    onChange={(v) => updateRepo(r.key, { provider: v as "github" | "bitbucket" })}
                    options={[
                      { value: "github", label: "github" },
                      { value: "bitbucket", label: "bitbucket" },
                    ]}
                  />
                </div>
                <div style={{ flex: 2, minWidth: 200 }}>
                  <TextInput
                    label="Repository"
                    placeholder="owner/repo or git URL"
                    value={r.repo}
                    onChange={(val) => updateRepo(r.key, { repo: val })}
                  />
                </div>
                <div style={{ width: 130 }}>
                  <TextInput
                    label="Branch"
                    placeholder="optional"
                    value={r.branch}
                    onChange={(val) => updateRepo(r.key, { branch: val })}
                  />
                </div>
                <div style={{ width: 120 }}>
                  <TextInput
                    label="Dir"
                    placeholder="optional"
                    value={r.dir}
                    onChange={(val) => updateRepo(r.key, { dir: val })}
                  />
                </div>
                <Button label="Remove" variant="ghost" clickAction={() => removeRepo(r.key)} />
              </HStack>
            ))}

            <HStack gap={2} wrap="wrap">
              <Button
                label="Create Session"
                variant="primary"
                isLoading={busy}
                clickAction={createSession}
              />
              <Button
                label="Delete Session + Data"
                variant="destructive"
                isDisabled={!sessionId}
                clickAction={() => {
                  if (sessionId) void deleteSessionById(sessionId);
                }}
              />
              <Button
                label="Git Status"
                variant="secondary"
                isDisabled={!sessionId}
                clickAction={checkRepoStatus}
              />
            </HStack>
          </VStack>
        </Card>

        <Card>
          <VStack gap={3}>
            <HStack justify="between" align="center">
              <Heading level={3}>Active Sessions ({activeSessions.length})</Heading>
              <Button label="Refresh Sessions" variant="secondary" clickAction={loadSessions} />
            </HStack>
            {activeSessions.length === 0 ? (
              <Text color="secondary">No active sessions.</Text>
            ) : (
              activeSessions.map((s) => (
                <Card key={s.id} variant={s.id === sessionId ? "default" : "muted"}>
                  <HStack justify="between" align="center" wrap="wrap" gap={2}>
                    <VStack gap={1}>
                      <HStack gap={2} align="center">
                        <Text weight="semibold">{s.id.slice(0, 8)}</Text>
                        <Badge variant="info" label={s.agent} />
                        <Badge variant="neutral" label={s.permission_mode} />
                        {s.id === sessionId && <Badge variant="success" label="attached" />}
                      </HStack>
                      <Text size="sm" color="secondary">
                        {s.repos.length > 0
                          ? `Repos: ${s.repos.map((r) => `${r.provider}:${r.repo}`).join(", ")}`
                          : `Workspace: ${s.cwd}`}
                      </Text>
                    </VStack>
                    <HStack gap={2}>
                      <Button
                        label={s.id === sessionId ? "Attached" : "Attach"}
                        variant="secondary"
                        isDisabled={s.id === sessionId}
                        clickAction={() => selectSession(s)}
                      />
                      <Button
                        label="Delete + Data"
                        variant="destructive"
                        clickAction={() => deleteSessionById(s.id)}
                      />
                    </HStack>
                  </HStack>
                </Card>
              ))
            )}
          </VStack>
        </Card>

        <Card>
          {showRaw ? (
            <pre className="terminal-log" style={{ maxHeight: 520 }}>
              {JSON.stringify(rawEvents, null, 2)}
            </pre>
          ) : (
            <div style={{ height: 520, display: "flex", flexDirection: "column" }}>
              <ChatLayout
                emptyState={
                  <EmptyState
                    title="No messages yet"
                    description="Create or attach a session, then send a message below."
                  />
                }
                composer={
                  <VStack gap={2}>
                    {pendingPerm && (
                      <Card variant="muted">
                        <VStack gap={2}>
                          <Text weight="semibold">Permission Requested</Text>
                          <pre className="terminal-log">
                            {JSON.stringify(pendingPerm.params?.toolCall || pendingPerm.params, null, 2)}
                          </pre>
                          <HStack gap={2} wrap="wrap">
                            {(pendingPerm.params?.options || []).map((o) => (
                              <Button
                                key={o.optionId}
                                label={o.name || o.optionId}
                                variant="primary"
                                clickAction={() => resolvePerm(o.optionId, false)}
                              />
                            ))}
                            <Button
                              label="Cancel"
                              variant="destructive"
                              clickAction={() => resolvePerm(null, true)}
                            />
                          </HStack>
                        </VStack>
                      </Card>
                    )}
                    <ChatComposer
                      value={prompt}
                      onChange={setPrompt}
                      onSubmit={sendPrompt}
                      onStop={cancelTurn}
                      isStopShown={isStreaming}
                      isDisabled={!sessionId}
                      placeholder={
                        sessionId
                          ? "Message the ACP agent..."
                          : "Create or attach a session to start chatting"
                      }
                    />
                  </VStack>
                }
              >
                {entries.length > 0 && (
                  <ChatMessageList>
                    {entries.map((entry) => {
                      if (entry.kind === "system") {
                        return (
                          <ChatSystemMessage
                            key={entry.id}
                            variant={entry.divider ? "divider" : "default"}
                          >
                            {entry.label}
                          </ChatSystemMessage>
                        );
                      }
                      if (entry.kind === "user") {
                        return (
                          <ChatMessage key={entry.id} sender="user">
                            <ChatMessageBubble>
                              <Markdown>{entry.text}</Markdown>
                            </ChatMessageBubble>
                          </ChatMessage>
                        );
                      }
                      return (
                        <ChatMessage key={entry.id} sender="assistant">
                          {entry.toolCalls.length > 0 && (
                            <ChatToolCalls calls={entry.toolCalls} />
                          )}
                          {entry.text && (
                            <ChatMessageBubble variant="ghost">
                              <Markdown>{entry.text}</Markdown>
                            </ChatMessageBubble>
                          )}
                        </ChatMessage>
                      );
                    })}
                  </ChatMessageList>
                )}
              </ChatLayout>
            </div>
          )}
        </Card>
      </VStack>
    </div>
  );
}
