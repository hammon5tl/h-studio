import { useEffect, useSyncExternalStore } from "react";
import { api } from "./bridge";
import { agentIsWorking, type AgentSession } from "./agent";

export type ChatIndicator = "working" | "success" | "error";
type Entry = { signature: string; unread?: "success" | "error" };
const key = "hstudio.chat-read-state.v1";
let entries: Record<string, Entry> = {};
try { entries = JSON.parse(localStorage.getItem(key) || "{}"); } catch { /* Storage may be unavailable. */ }
let indicators: Record<string, ChatIndicator> = {};
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
function publish() {
  try { localStorage.setItem(key, JSON.stringify(entries)); } catch { /* Session-only state still works. */ }
  for (const listener of listeners) listener();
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
    const previous = entries[session.id];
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
  // This runs on a timer. Notify, and write to storage, only for real changes.
  if (JSON.stringify([retained, next]) === JSON.stringify([entries, indicators])) return;
  entries = retained;
  indicators = next;
  publish();
}
export function markChatRead(id: string) {
  if (!entries[id]?.unread) return;
  entries[id] = { ...entries[id], unread: undefined };
  const next = { ...indicators }; delete next[id]; indicators = next;
  publish();
}
export function useChatIndicators(poll = false) {
  const value = useSyncExternalStore(subscribe, () => indicators, () => indicators);
  useEffect(() => {
    if (!poll) return;
    let disposed = false, pending = false;
    const refresh = async () => {
      if (pending) return;
      pending = true;
      try { const sessions = await api.agentSessions(); if (!disposed) updateChatIndicators(sessions); }
      catch { /* Passive badges must never surface service errors. */ }
      finally { pending = false; }
    };
    void refresh();
    const timer = window.setInterval(() => void refresh(), 1500);
    return () => { disposed = true; clearInterval(timer); };
  }, [poll]);
  return value;
}
export function aggregateChatIndicator(values: Record<string, ChatIndicator>): ChatIndicator | undefined {
  const states = Object.values(values);
  return states.includes("error") ? "error" : states.includes("success") ? "success"
    : states.includes("working") ? "working" : undefined;
}
