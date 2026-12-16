import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Card } from "@astryxdesign/core/Card";
import { HStack, VStack } from "@astryxdesign/core/Layout";
import { Selector } from "@astryxdesign/core/Selector";
import { Heading, Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";
import type { RepoRow, SessionSummary } from "../types";

interface WorkspacePanelProps {
  repos: RepoRow[];
  onAddRepo: () => void;
  onUpdateRepo: (key: number, patch: Partial<RepoRow>) => void;
  onRemoveRepo: (key: number) => void;
  sessionId: string | null;
  busy: boolean;
  onCreateSession: () => void;
  onDeleteSession: (id: string) => void;
  onCheckRepoStatus: () => void;
  activeSessions: SessionSummary[];
  onRefreshSessions: () => void;
  onSelectSession: (s: SessionSummary) => void;
}

export function WorkspacePanel({
  repos,
  onAddRepo,
  onUpdateRepo,
  onRemoveRepo,
  sessionId,
  busy,
  onCreateSession,
  onDeleteSession,
  onCheckRepoStatus,
  activeSessions,
  onRefreshSessions,
  onSelectSession,
}: WorkspacePanelProps) {
  return (
    <>
      <Card>
        <VStack gap={3}>
          <HStack justify="between" align="center">
            <Heading level={3}>Multi-Repo Workspace (GitHub &amp; Bitbucket)</Heading>
            <Button label="+ Add Repo" variant="secondary" clickAction={onAddRepo} />
          </HStack>

          {repos.map((r) => (
            <HStack key={r.key} gap={2} align="end" wrap="wrap">
              <div style={{ width: 130 }}>
                <Selector
                  label="Provider"
                  value={r.provider}
                  onChange={(v) => onUpdateRepo(r.key, { provider: v as "github" | "bitbucket" })}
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
                  onChange={(val) => onUpdateRepo(r.key, { repo: val })}
                />
              </div>
              <div style={{ width: 130 }}>
                <TextInput
                  label="Branch"
                  placeholder="optional"
                  value={r.branch}
                  onChange={(val) => onUpdateRepo(r.key, { branch: val })}
                />
              </div>
              <div style={{ width: 120 }}>
                <TextInput
                  label="Dir"
                  placeholder="optional"
                  value={r.dir}
                  onChange={(val) => onUpdateRepo(r.key, { dir: val })}
                />
              </div>
              <Button label="Remove" variant="ghost" clickAction={() => onRemoveRepo(r.key)} />
            </HStack>
          ))}

          <HStack gap={2} wrap="wrap">
            <Button
              label="Create Session"
              variant="primary"
              isLoading={busy}
              clickAction={onCreateSession}
            />
            <Button
              label="Delete Session + Data"
              variant="destructive"
              isDisabled={!sessionId}
              clickAction={() => {
                if (sessionId) onDeleteSession(sessionId);
              }}
            />
            <Button
              label="Git Status"
              variant="secondary"
              isDisabled={!sessionId}
              clickAction={onCheckRepoStatus}
            />
          </HStack>
        </VStack>
      </Card>

      <Card>
        <VStack gap={3}>
          <HStack justify="between" align="center">
            <Heading level={3}>Active Sessions ({activeSessions.length})</Heading>
            <Button label="Refresh Sessions" variant="secondary" clickAction={onRefreshSessions} />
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
                      clickAction={() => onSelectSession(s)}
                    />
                    <Button
                      label="Delete + Data"
                      variant="destructive"
                      clickAction={() => onDeleteSession(s.id)}
                    />
                  </HStack>
                </HStack>
              </Card>
            ))
          )}
        </VStack>
      </Card>
    </>
  );
}
