import { useEffect, useSyncExternalStore } from "react";
import { api } from "./bridge";
import { agentIsWorking, type AgentSession } from "./agent";

export type ChatIndicator = "working" | "success" | "error";
type Entry = { signature: string; unread?: "success" | "error" };
const key = "hstudio.chat-read-state.v1";
function loadEntries(): Record<string, Entry> {
  try {
    const raw = JSON.parse(localStorage.getItem(key) || "{}");
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
    const loaded: Record<string, Entry> = {};
    for (const [id, value] of Object.entries(raw)) {
      if (id === "__proto__" || !value || typeof value !== "object" || Array.isArray(value)) continue;
      const entry = value as Record<string, unknown>;
      if (typeof entry.signature !== "string") continue;
      const unread = entry.unread === "success" || entry.unread === "error" ? entry.unread : undefined;
      loaded[id] = unread ? { signature: entry.signature, unread } : { signature: entry.signature };
    }
    return loaded;
  } catch {
    /* Storage may be unavailable. */
    return {};
  }
}

let entries: Record<string, Entry> = loadEntries();
let indicators: Record<string, ChatIndicator> = {};
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
function persist() {
  try { localStorage.setItem(key, JSON.stringify(entries)); } catch { /* Session-only state still works. */ }
}
function notify() {
  for (const listener of listeners) listener();
}
function sameEntries(a: Record<string, Entry>, b: Record<string, Entry>) {
  const keys = Object.keys(a);
  if (keys.length !== Object.keys(b).length) return false;
  for (const id of keys) {
    if (!Object.hasOwn(b, id)) return false;
    const left = a[id], right = b[id];
    if (left.signature !== right.signature || left.unread !== right.unread) return false;
  }
  return true;
}
function sameIndicators(a: Record<string, ChatIndicator>, b: Record<string, ChatIndicator>) {
  const keys = Object.keys(a);
  if (keys.length !== Object.keys(b).length) return false;
  for (const id of keys) if (!Object.hasOwn(b, id) || a[id] !== b[id]) return false;
  return true;
}
export function completionSignature(session: AgentSession) {
  // Titles, profile edits and other metadata changes do not make a reply unread.
  return JSON.stringify([session.usage.promptTokens, session.usage.completionTokens,
    session.status, session.lastError]);
}
export function updateChatIndicators(sessions: AgentSession[]) {
  const next: typeof indicators = {};
  const retained: typeof entries = {};
  for (const session of sessions) {
    const signature = completionSignature(session);
    const previous = Object.hasOwn(entries, session.id) ? entries[session.id] : undefined;
    const entry: Entry = { signature, unread: previous?.unread };
    if (agentIsWorking(session.status)) {
      entry.unread = undefined;
      next[session.id] = "working";
    } else {
      if (previous && previous.signature !== signature) {
        entry.unread = session.status === "error" ? "error"
          : session.status === "idle" && session.usage.lastRequestCompleted ? "success" : undefined;
      }
      if (entry.unread) next[session.id] = entry.unread;
    }
    retained[session.id] = entry;
  }
  if (!sameEntries(entries, retained)) {
    entries = retained;
    persist();
  }
  if (!sameIndicators(indicators, next)) {
    indicators = next;
    notify();
  }
}
export function markChatRead(id: string) {
  if (!Object.hasOwn(entries, id) || !entries[id]?.unread) return;
  entries = { ...entries, [id]: { signature: entries[id].signature } };
  persist();
  if (Object.hasOwn(indicators, id)) {
    const next = { ...indicators };
    delete next[id];
    indicators = next;
    notify();
  }
}
export function useChatIndicators(poll = false) {
  const value = useSyncExternalStore(subscribe, () => indicators, () => indicators);
  useEffect(() => {
    if (!poll) return;
    let disposed = false, pending = false;
    let timer: ReturnType<typeof window.setInterval> | undefined;
    const refresh = async () => {
      if (pending) return;
      pending = true;
      try { const sessions = await api.agentSessions(); if (!disposed) updateChatIndicators(sessions); }
      catch { /* Passive badges must never surface service errors. */ }
      finally { pending = false; }
    };
    const stop = () => {
      if (timer !== undefined) {
        window.clearInterval(timer);
        timer = undefined;
      }
    };
    const start = () => {
      if (disposed || timer !== undefined) return;
      void refresh();
      timer = window.setInterval(() => {
        if (typeof document === "undefined" || !document.hidden) void refresh();
      }, 1500);
    };
    const onVisibility = () => {
      if (typeof document !== "undefined" && document.hidden) stop();
      else start();
    };
    onVisibility();
    if (typeof document !== "undefined") document.addEventListener("visibilitychange", onVisibility);
    return () => {
      disposed = true;
      stop();
      if (typeof document !== "undefined") document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [poll]);
  return value;
}
export function aggregateChatIndicator(values: Record<string, ChatIndicator>): ChatIndicator | undefined {
  const states = Object.values(values);
  return states.includes("error") ? "error" : states.includes("success") ? "success"
    : states.includes("working") ? "working" : undefined;
}
