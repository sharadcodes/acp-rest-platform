import type { ChatToolCallItem, ChatToolCallStatus } from "@astryxdesign/core/Chat";

export interface AgentSpec {
  id: string;
  name: string;
}

export interface SessionSummary {
  id: string;
  agent: string;
  acp_session_id: string;
  cwd: string;
  repos: Array<{ provider: string; repo: string }>;
  permission_mode: string;
}

export interface RepoRow {
  key: number;
  provider: "github" | "bitbucket";
  repo: string;
  branch: string;
  dir: string;
}

export interface LoginState {
  login_id: string;
  agent: string;
  status: "pending" | "completed" | "failed";
  urls: string[];
  output: string;
}

export interface PermissionRequest {
  perm_id: string;
  params: {
    toolCall?: unknown;
    options?: Array<{ optionId: string; name?: string }>;
  };
}

export type ChatEntry =
  | { id: string; kind: "user"; text: string }
  | { id: string; kind: "assistant"; text: string; toolCalls: ChatToolCallItem[] }
  | { id: string; kind: "system"; label: string; divider?: boolean };

export function mapToolStatus(status?: string): ChatToolCallStatus {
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
