import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { HStack, VStack } from "@astryxdesign/core/Layout";
import { Selector } from "@astryxdesign/core/Selector";
import { Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";
import type { AgentSpec, LoginState } from "../types";

interface AgentPanelProps {
  apiKey: string;
  onApiKeyChange: (val: string) => void;
  agents: AgentSpec[];
  selectedAgent: string;
  onSelectAgent: (val: string) => void;
  permMode: string;
  onSelectPermMode: (val: string) => void;
  onRefreshAgents: () => void;
  onStartLogin: () => void;
  loginState: LoginState | null;
  loginCode: string;
  onLoginCodeChange: (val: string) => void;
  onSubmitLoginCode: () => void;
}

export function AgentPanel({
  apiKey,
  onApiKeyChange,
  agents,
  selectedAgent,
  onSelectAgent,
  permMode,
  onSelectPermMode,
  onRefreshAgents,
  onStartLogin,
  loginState,
  loginCode,
  onLoginCodeChange,
  onSubmitLoginCode,
}: AgentPanelProps) {
  return (
    <Card>
      <VStack gap={3}>
        <HStack gap={2} align="end" wrap="wrap">
          <div style={{ flex: 1, minWidth: 220 }}>
            <TextInput
              label="API Key (optional Bearer token)"
              type="password"
              value={apiKey}
              onChange={onApiKeyChange}
              placeholder="Leave blank if API_KEY is unset"
            />
          </div>
          <Button label="Refresh Agents" variant="secondary" clickAction={onRefreshAgents} />
        </HStack>

        <HStack gap={2} align="end" wrap="wrap">
          <div style={{ flex: 1, minWidth: 220 }}>
            <Selector
              label="Agent"
              value={selectedAgent}
              onChange={(val) => onSelectAgent(String(val))}
              options={agents.map((a) => ({ value: a.id, label: `${a.id} — ${a.name}` }))}
            />
          </div>
          <div style={{ minWidth: 180 }}>
            <Selector
              label="Permission Mode"
              value={permMode}
              onChange={(val) => onSelectPermMode(String(val))}
              options={[
                { value: "auto_approve", label: "auto_approve" },
                { value: "interactive", label: "interactive" },
              ]}
            />
          </div>
          <Button label="Login Agent (OAuth)" variant="secondary" clickAction={onStartLogin} />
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
                <a
                  key={u}
                  href={u}
                  target="_blank"
                  rel="noreferrer"
                  style={{ color: "#60a5fa", wordBreak: "break-all" }}
                >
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
                      onChange={onLoginCodeChange}
                    />
                  </div>
                  <Button label="Submit Code" variant="primary" clickAction={onSubmitLoginCode} />
                </HStack>
              )}
              <pre className="terminal-log">{loginState.output}</pre>
            </VStack>
          </Card>
        )}
      </VStack>
    </Card>
  );
}
