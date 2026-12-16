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
} from "@astryxdesign/core/Chat";
import { EmptyState } from "@astryxdesign/core/EmptyState";
import { HStack, VStack } from "@astryxdesign/core/Layout";
import { Markdown } from "@astryxdesign/core/Markdown";
import { Text } from "@astryxdesign/core/Text";
import type { ChatEntry, PermissionRequest } from "../types";

interface ChatPanelProps {
  showRaw: boolean;
  rawEvents: unknown[];
  entries: ChatEntry[];
  pendingPerm: PermissionRequest | null;
  onResolvePerm: (optionId: string | null, cancelled: boolean) => void;
  prompt: string;
  onPromptChange: (val: string) => void;
  onSendPrompt: (val: string) => void;
  onCancelTurn: () => void;
  isStreaming: boolean;
  sessionId: string | null;
}

export function ChatPanel({
  showRaw,
  rawEvents,
  entries,
  pendingPerm,
  onResolvePerm,
  prompt,
  onPromptChange,
  onSendPrompt,
  onCancelTurn,
  isStreaming,
  sessionId,
}: ChatPanelProps) {
  return (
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
                            clickAction={() => onResolvePerm(o.optionId, false)}
                          />
                        ))}
                        <Button
                          label="Cancel"
                          variant="destructive"
                          clickAction={() => onResolvePerm(null, true)}
                        />
                      </HStack>
                    </VStack>
                  </Card>
                )}
                <ChatComposer
                  value={prompt}
                  onChange={onPromptChange}
                  onSubmit={onSendPrompt}
                  onStop={onCancelTurn}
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
                      {entry.toolCalls.length > 0 && <ChatToolCalls calls={entry.toolCalls} />}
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
  );
}
