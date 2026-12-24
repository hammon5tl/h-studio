import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { AgentSession } from "./agent";
const reactState = {
  subscribe: null as ((listener: () => void) => () => void) | null,
  effect: null as (() => void | (() => void)) | null,
};
vi.mock("react", () => ({
  useSyncExternalStore: (subscribe: (listener: () => void) => () => void, snapshot: () => unknown) => {
    reactState.subscribe = subscribe;
    return snapshot();
  },
  useEffect: (effect: () => void | (() => void)) => {
    reactState.effect = effect;
  },
}));
const agentSessions = vi.fn<() => Promise<AgentSession[]>>();
vi.mock("./bridge", () => ({ api: { agentSessions } }));
const session = (status: string, tokens = 0, id = "chat") => ({ id, title: "Chat", status,
  usage: { promptTokens: tokens, completionTokens: tokens, lastRequestCompleted: status === "idle" },
  lastError: status === "error" ? "Failed" : null }) as AgentSession;
beforeEach(() => {
  vi.resetModules();
  reactState.subscribe = null;
  reactState.effect = null;
  agentSessions.mockReset();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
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
test("user interruptions do not produce success or error badges", async () => {
  const module = await import("./chatIndicators");
  module.updateChatIndicators([session("running")]);
  module.updateChatIndicators([session("cancelled", 5)]);
  expect(module.useChatIndicators()).toEqual({});
});
test("unchanged updates keep snapshot identity and skip notifications and storage writes", async () => {
  const store = new Map<string, string>();
  const setItem = vi.fn((k: string, v: string) => { store.set(k, v); });
  vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem });
  const { updateChatIndicators, useChatIndicators } = await import("./chatIndicators");
  const first = useChatIndicators();
  const listener = vi.fn();
  const unsubscribe = reactState.subscribe!(listener);
  updateChatIndicators([session("idle")]);
  expect(useChatIndicators()).toBe(first);
  expect(listener).not.toHaveBeenCalled();
  expect(setItem).toHaveBeenCalledTimes(1);

  updateChatIndicators([session("idle")]);
  expect(useChatIndicators()).toBe(first);
  expect(listener).not.toHaveBeenCalled();
  expect(setItem).toHaveBeenCalledTimes(1);

  updateChatIndicators([session("running")]);
  const working = useChatIndicators();
  expect(working).toEqual({ chat: "working" });
  expect(listener).toHaveBeenCalledTimes(1);
  expect(setItem).toHaveBeenCalledTimes(2);

  updateChatIndicators([session("running")]);
  expect(useChatIndicators()).toBe(working);
  expect(listener).toHaveBeenCalledTimes(1);
  expect(setItem).toHaveBeenCalledTimes(2);
  unsubscribe();
});
test("corrupted non-object localStorage state falls back safely", async () => {
  const setItem = vi.fn();
  vi.stubGlobal("localStorage", { getItem: () => "null", setItem });
  const { updateChatIndicators, markChatRead, useChatIndicators } = await import("./chatIndicators");
  expect(() => updateChatIndicators([session("running")])).not.toThrow();
  expect(useChatIndicators()).toEqual({ chat: "working" });
  expect(() => markChatRead("chat")).not.toThrow();
});
test("polling pauses while the document is hidden and resumes on visibilitychange", async () => {
  vi.useFakeTimers();
  let hidden = false;
  const listeners = new Map<string, Set<() => void>>();
  const doc = {
    get hidden() { return hidden; },
    addEventListener: (name: string, fn: () => void) => {
      if (!listeners.has(name)) listeners.set(name, new Set());
      listeners.get(name)!.add(fn);
    },
    removeEventListener: (name: string, fn: () => void) => { listeners.get(name)?.delete(fn); },
  };
  vi.stubGlobal("document", doc);
  vi.stubGlobal("window", { setInterval: globalThis.setInterval, clearInterval: globalThis.clearInterval });
  agentSessions.mockResolvedValue([session("idle")]);

  const { useChatIndicators } = await import("./chatIndicators");
  useChatIndicators(true);
  const cleanup = reactState.effect!();
  await vi.advanceTimersByTimeAsync(0);
  expect(agentSessions).toHaveBeenCalledTimes(1);

  await vi.advanceTimersByTimeAsync(1500);
  expect(agentSessions).toHaveBeenCalledTimes(2);

  hidden = true;
  for (const fn of listeners.get("visibilitychange") || []) fn();
  await vi.advanceTimersByTimeAsync(6000);
  expect(agentSessions).toHaveBeenCalledTimes(2);

  hidden = false;
  for (const fn of listeners.get("visibilitychange") || []) fn();
  await vi.advanceTimersByTimeAsync(0);
  expect(agentSessions).toHaveBeenCalledTimes(3);

  await vi.advanceTimersByTimeAsync(1500);
  expect(agentSessions).toHaveBeenCalledTimes(4);

  cleanup?.();
  await vi.advanceTimersByTimeAsync(3000);
  expect(agentSessions).toHaveBeenCalledTimes(4);
  expect(listeners.get("visibilitychange")?.size ?? 0).toBe(0);
});
test("polling stays idle if mounted while the document is already hidden", async () => {
  vi.useFakeTimers();
  let hidden = true;
  const listeners = new Map<string, Set<() => void>>();
  const doc = {
    get hidden() { return hidden; },
    addEventListener: (name: string, fn: () => void) => {
      if (!listeners.has(name)) listeners.set(name, new Set());
      listeners.get(name)!.add(fn);
    },
    removeEventListener: (name: string, fn: () => void) => { listeners.get(name)?.delete(fn); },
  };
  vi.stubGlobal("document", doc);
  vi.stubGlobal("window", { setInterval: globalThis.setInterval, clearInterval: globalThis.clearInterval });
  agentSessions.mockResolvedValue([session("idle")]);

  const { useChatIndicators } = await import("./chatIndicators");
  useChatIndicators(true);
  const cleanup = reactState.effect!();
  await vi.advanceTimersByTimeAsync(4500);
  expect(agentSessions).not.toHaveBeenCalled();

  hidden = false;
  for (const fn of listeners.get("visibilitychange") || []) fn();
  await vi.advanceTimersByTimeAsync(0);
  expect(agentSessions).toHaveBeenCalledTimes(1);
  cleanup?.();
});
