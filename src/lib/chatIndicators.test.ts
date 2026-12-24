import { beforeEach, expect, test, vi } from "vitest";
import type { AgentSession } from "./agent";
vi.mock("react", () => ({ useSyncExternalStore: (_: unknown, snapshot: () => unknown) => snapshot(), useEffect: () => {} }));
vi.mock("./bridge", () => ({ api: { agentSessions: vi.fn() } }));
const session = (status: string, tokens = 0) => ({ id: "chat", title: "Chat", status,
  usage: { promptTokens: tokens, completionTokens: tokens, lastRequestCompleted: status === "idle" },
  lastError: status === "error" ? "Failed" : null }) as AgentSession;
beforeEach(() => vi.resetModules());
test("working becomes an unread result, read clears it, metadata edits do not restore it", async () => {
  const { updateChatIndicators, markChatRead, aggregateChatIndicator, useChatIndicators } = await import("./chatIndicators");
  // Capture the external-store snapshot without mounting React.
  const state = () => useChatIndicators();
  updateChatIndicators([session("idle")]); expect(state()).toEqual({});
  updateChatIndicators([session("running")]); expect(state()).toEqual({ chat: "working" });
  updateChatIndicators([session("idle", 10)]); expect(state()).toEqual({ chat: "success" });
  markChatRead("chat"); expect(state()).toEqual({});
  updateChatIndicators([{ ...session("idle", 10), title: "Renamed" }]); expect(state()).toEqual({});
  updateChatIndicators([session("running", 10)]);
  updateChatIndicators([session("error", 11)]); expect(state()).toEqual({ chat: "error" });
  expect(aggregateChatIndicator({ a: "working", b: "error", c: "success" })).toBe("error");
  updateChatIndicators([]); expect(state()).toEqual({});
});
test("polling unchanged chats does not notify the interface again", async () => {
  const { updateChatIndicators, useChatIndicators } = await import("./chatIndicators");
  updateChatIndicators([session("running")]);
  const shown = useChatIndicators();
  updateChatIndicators([session("running")]);
  expect(useChatIndicators()).toBe(shown);
});
test("user interruptions do not produce success or error badges", async () => {
  const module = await import("./chatIndicators");
  module.updateChatIndicators([session("running")]);
  module.updateChatIndicators([session("cancelled", 5)]);
  expect(module.useChatIndicators()).toEqual({});
});
