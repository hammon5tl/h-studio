import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { flushSync } from "react-dom";
import type { AgentMessage, AgentSession, AgentToolCall, ActiveWork, ImageGenerationProgress } from "./lib/agent";
import { agentIsWorking, humanTool } from "./lib/agent";
import {
  finalTurnMessage,
  formatWorkDuration,
  groupChatTurns,
  type ChatTurn,
} from "./lib/chatTurns";
import { ChatArtifact, artifactId } from "./ChatArtifact";
import { messageArtifacts, type MessageArtifactReference } from "./lib/messageArtifacts";
import { ChatMarkdown } from "./ChatMarkdown";
import { Disclosure, DisclosureStateContext, type DisclosureStateCache } from "./Disclosure";
import { Icon } from "./icons";
import { Spinner } from "./Spinner";
import { ToolIcon } from "./ToolIcon";
import { workflowToolLabel } from "./lib/toolPresentation";
import { Button } from "./ui";
import { estimateTurnHeight, turnLayoutVersion, VIRTUAL_TRANSCRIPT_MIN_TURNS } from "./lib/virtualTranscript";
import { TranscriptScrollIntent } from "./lib/transcriptScroll";
import { loadPercent, modelLoadSuffix } from "./lib/modelLoadProgress";
import "./chat-transcript.css";

const LAZY_DETAIL_LENGTH = 2048;

export interface ChatTranscriptScrollControl {
  cancelPendingScroll: () => void;
  scrollToEnd: () => boolean;
  scrollToOffset: (offset: number, options?: {behavior?: "auto" | "smooth" | "instant"}) => void;
}
interface TranscriptMemory {
  disclosures: DisclosureStateCache;
  sizes: Map<string, {width: number; height: number; version: string}>;
  estimates: Map<string, {width: number; height: number; version: string}>;
  geometry?: {width: number; margin: number};
  turnIds?: Set<string>;
}
interface TranscriptAnchor {key: string; index: number; within: number; pinned: boolean}
// Small metadata only. Never retain a second copy of chat messages/artifacts.
const transcriptMemories = new Map<string, TranscriptMemory>();
function transcriptMemory(id: string): TranscriptMemory {
  const memory: TranscriptMemory = transcriptMemories.get(id) || {disclosures: new Map(), sizes: new Map(), estimates: new Map()};
  transcriptMemories.delete(id);
  transcriptMemories.set(id, memory);
  while (transcriptMemories.size > 8) transcriptMemories.delete(transcriptMemories.keys().next().value!);
  return memory;
}

export function ChatTranscript({
  session,
  workingLabel,
  activeWork,
  failure,
  onCopy,
  onReplace,
  children,
  scrollElementRef,
  scrollControlRef,
  scrollIntent,
}: {
  session: AgentSession;
  workingLabel: string;
  activeWork?: ActiveWork | null;
  failure?: string | null;
  onCopy: (text: string) => void;
  /** Edit or regenerate the latest turn. */
  onReplace?: (message: AgentMessage, edit: boolean) => void;
  children?: ReactNode;
  scrollElementRef?: RefObject<HTMLDivElement | null>;
  scrollControlRef?: RefObject<ChatTranscriptScrollControl | null>;
  scrollIntent?: TranscriptScrollIntent;
}) {
  const ownScrollIntent = useRef(new TranscriptScrollIntent());
  const turns = useMemo(() => groupChatTurns(session.messages), [session.messages]);
  const currentFailure = ["error", "interrupted"].includes(session.status) ? session.lastError : null;
  const sendFailure = failure || session.sendError;
  const baseline = useRef<{id: string; messages: ReadonlyMap<string, {content: boolean; reasoning: boolean}>} | null>(null);
  if (baseline.current?.id !== session.id)
    baseline.current = {id: session.id, messages: new Map(session.messages.map(message => [message.id, {content: !!message.content, reasoning: !!message.reasoning}]))};
  const memory = useMemo(() => transcriptMemory(session.id), [session.id]);
  useEffect(() => {
    const current = new Set(turns.map(turn => turn.id));
    const removed = [...(memory.turnIds || [])].filter(id => !current.has(id));
    if (removed.length) {
      for (const id of removed) {memory.sizes.delete(id); memory.estimates.delete(id);}
      for (const key of memory.disclosures.keys()) if (removed.some(id => key.startsWith(`${id}:`))) memory.disclosures.delete(key);
    }
    memory.turnIds = current;
  }, [turns, memory]);
  const statusFor = useCallback((index: number) => index === turns.length - 1 ? session.status : turns[index].user?.turnStatus || "idle", [turns, session.status]);
  const renderTurn = (index: number) => {
    const turn = turns[index];
    const latest = index === turns.length - 1;
    return <Turn key={turn.id} turn={turn} status={statusFor(index)} workingLabel={latest ? workingLabel : "Working"}
      activeWork={latest ? activeWork : null}
      imageGeneration={latest ? session.imageGeneration : undefined}
      failure={(latest ? currentFailure : null) || turn.user?.turnError} onCopy={onCopy}
      onReplace={latest && !agentIsWorking(session.status) ? onReplace : undefined}
      baseline={baseline.current!.messages} toolIcons={session.toolIcons}>{latest ? children : null}</Turn>;
  };
  const largeContent = session.messages.reduce((total, message) => total + message.content.length + (message.reasoning?.length || 0), 0) >= 64 * 1024;
  const virtual = !!scrollElementRef && (turns.length >= VIRTUAL_TRANSCRIPT_MIN_TURNS || (turns.length > 1 && largeContent));
  useLayoutEffect(() => {
    const host = scrollElementRef?.current;
    if (virtual || !host) return;
    const rows = [...host.querySelectorAll<HTMLElement>(".agent-transcript-content > .agent-turn")];
    const hostBox = host.getBoundingClientRect();
    for (const [index, row] of rows.entries()) {
      const turn = turns[index];
      if (!turn) continue;
      const box = row.getBoundingClientRect();
      const width = Math.round(box.width);
      if (!index) memory.geometry = {width, margin: Math.round(box.top - hostBox.top - host.clientTop + host.scrollTop)};
      memory.sizes.set(turn.id, {width, height: box.height + (parseFloat(getComputedStyle(row).marginTop) || 0), version: turnLayoutVersion(turn, statusFor(index))});
    }
  });
  return (
    <DisclosureStateContext.Provider value={memory.disclosures}>
      {virtual ? <VirtualTurns key={session.id} turns={turns} statusFor={statusFor} renderTurn={renderTurn}
        sendFailure={sendFailure} memory={memory} scrollElementRef={scrollElementRef} scrollControlRef={scrollControlRef}
        scrollIntent={scrollIntent || ownScrollIntent.current} />
        : turns.map((_, index) => renderTurn(index))}
      {!turns.length && currentFailure && <TurnError text={currentFailure} />}
      {!virtual && sendFailure && <TurnError text={sendFailure} />}
    </DisclosureStateContext.Provider>
  );
}

function VirtualTurns({turns, statusFor, renderTurn, sendFailure, memory, scrollElementRef, scrollControlRef, scrollIntent}: {
  turns: ChatTurn[]; statusFor: (index: number) => string; renderTurn: (index: number) => ReactNode;
  sendFailure?: string | null; memory: TranscriptMemory; scrollElementRef: RefObject<HTMLDivElement | null>;
  scrollControlRef?: RefObject<ChatTranscriptScrollControl | null>;
  scrollIntent: TranscriptScrollIntent;
}) {
  const container = useRef<HTMLDivElement>(null);
  const [geometry, setGeometry] = useState(memory.geometry || {width: 840, margin: 0});
  const geometryRef = useRef(geometry);
  geometryRef.current = geometry;
  const pendingScroll = useRef<{offset?: number; behavior?: "auto" | "smooth" | "instant"} | null>(null);
  const offsetFrame = useRef<number | null>(null);
  const stableAnchor = useRef<TranscriptAnchor | null>(null);
  const widthAnchor = useRef<TranscriptAnchor | null>(null);
  const count = turns.length + (sendFailure ? 1 : 0);
  const keys = useMemo(() => [...turns.map(turn => turn.id), ...(sendFailure ? ["$send-error"] : [])], [turns, !!sendFailure]);
  const versions = useMemo(() => [...turns.map((turn, index) => turnLayoutVersion(turn, statusFor(index))), ...(sendFailure ? [sendFailure] : [])], [turns, statusFor, sendFailure]);
  const getItemKey = useCallback((index: number) => keys[index], [keys]);
  const estimateSize = (index: number) => {
    const cached = memory.sizes.get(keys[index]);
    if (cached?.width === geometry.width && cached.version === versions[index]) return cached.height;
    const estimated = memory.estimates.get(keys[index]);
    if (estimated?.width === geometry.width && estimated.version === versions[index]) return estimated.height;
    const gap = index > 0 && index < turns.length && !finalTurnMessage(turns[index - 1], statusFor(index - 1)) ? 24 : 0;
    const height = turns[index] ? estimateTurnHeight(turns[index], statusFor(index), geometry.width) + gap : 80;
    memory.estimates.set(keys[index], {width: geometry.width, height, version: versions[index]});
    return height;
  };
  const virtualizer = useVirtualizer<HTMLDivElement, HTMLDivElement>({
    count, getScrollElement: () => scrollElementRef.current, getItemKey, estimateSize,
    // Harness is the sole end-follow owner. TanStack still preserves keyed
    // reading anchors and measurements above the viewport, but must not start
    // another end jump while the parent is settling the current one.
    anchorTo: "end", followOnAppend: false, scrollEndThreshold: -1, overscan: 4,
    initialOffset: () => scrollElementRef.current?.scrollTop || 0,
    scrollMargin: geometry.margin, useAnimationFrameWithResizeObserver: true,
    onChange: instance => {
      // A new DOM width can be delivered before its new size estimates render.
      // Keep the last anchor from the old, internally consistent coordinate
      // system rather than reinterpreting its scrollTop using the new estimates.
      if (!container.current || Math.round(container.current.getBoundingClientRect().width) !== geometryRef.current.width || widthAnchor.current) return;
      const offset = instance.scrollOffset || 0;
      const item = instance.getVirtualItemForOffset(offset);
      if (item) stableAnchor.current = {key: String(item.key), index: item.index, within: offset - item.start, pinned: scrollIntent.following};
    },
    measureElement: (element, entry) => {
      const index = Number(element.dataset.index);
      const height = entry?.borderBoxSize?.[0]?.blockSize ?? element.getBoundingClientRect().height;
      const width = Math.round(entry?.borderBoxSize?.[0]?.inlineSize ?? element.getBoundingClientRect().width);
      if (keys[index]) memory.sizes.set(keys[index], {width, height, version: versions[index]});
      return height;
    },
  });
  const previousWidth = useRef(geometry.width);
  const measuredWidth = useRef(false);
  const cancelPendingScroll = useCallback(() => {
    pendingScroll.current = null;
    if (offsetFrame.current !== null) cancelAnimationFrame(offsetFrame.current);
    offsetFrame.current = null;
    virtualizer.cancelScroll();
    if (widthAnchor.current) widthAnchor.current.pinned = false;
    if (stableAnchor.current) stableAnchor.current.pinned = false;
  }, [virtualizer]);
  const flushScroll = useCallback(() => {
    if (!pendingScroll.current || !virtualizer.scrollElement || !virtualizer.scrollRect?.height || !container.current ||
      !virtualizer.getVirtualItems().length || Math.round(container.current.getBoundingClientRect().width) !== geometryRef.current.width ||
      Math.abs(container.current.getBoundingClientRect().height - virtualizer.getTotalSize()) > 1) return;
    const intent = pendingScroll.current;
    if (intent.offset !== undefined) {
      virtualizer.scrollToOffset(intent.offset, {behavior: "instant"});
      if (offsetFrame.current !== null) return;
      let previousHeight = -1;
      let settledFrames = 0;
      const restore = () => {
        offsetFrame.current = null;
        if (pendingScroll.current !== intent) return;
        const host = scrollElementRef.current, node = container.current;
        if (!host || !node) return;
        const box = node.getBoundingClientRect();
        if (Math.round(box.width) === geometryRef.current.width && Math.abs(box.height - virtualizer.getTotalSize()) <= 1) {
          virtualizer.scrollToOffset(intent.offset!, {behavior: "instant"});
          const height = host.scrollHeight;
          const target = Math.min(intent.offset!, Math.max(0, height - host.clientHeight));
          settledFrames = Math.abs(host.scrollTop - target) <= 1 && height === previousHeight ? settledFrames + 1 : 0;
          previousHeight = height;
          if (settledFrames >= 2) {pendingScroll.current = null; return;}
        }
        offsetFrame.current = requestAnimationFrame(restore);
      };
      offsetFrame.current = requestAnimationFrame(restore);
    } else {
      pendingScroll.current = null;
      virtualizer.scrollToEnd({behavior: "instant"});
    }
  }, [virtualizer]);
  useLayoutEffect(() => () => {
    if (offsetFrame.current !== null) cancelAnimationFrame(offsetFrame.current);
    offsetFrame.current = null;
  }, []);
  useLayoutEffect(() => {
    const host = scrollElementRef.current, node = container.current;
    if (!host || !node) return;
    host.setAttribute("data-virtual-transcript", "");
    const measure = (fromObserver = false) => {
      const hostBox = host.getBoundingClientRect(), box = node.getBoundingClientRect();
      const width = Math.round(box.width);
      const margin = Math.round(box.top - hostBox.top - host.clientTop + host.scrollTop);
      if (width !== geometryRef.current.width && !widthAnchor.current) widthAnchor.current = stableAnchor.current;
      memory.geometry = {width, margin};
      const update = () => setGeometry(before => before.width === width && before.margin === margin ? before : {width, margin});
      // Width and row estimates must commit in the same paint. Otherwise the
      // browser can show a resized viewport with the old virtual coordinates.
      if (fromObserver && width !== geometryRef.current.width) flushSync(update);
      else update();
    };
    measure();
    const observer = new ResizeObserver(() => measure(true));
    observer.observe(host); observer.observe(node);
    return () => {observer.disconnect(); host.removeAttribute("data-virtual-transcript");};
  }, [scrollElementRef, virtualizer.scrollElement, memory]);
  useLayoutEffect(() => {
    if (previousWidth.current === geometry.width) {
      // The initial estimate can differ from the first committed width.
      // Mark it established only once the geometry actually matches the DOM.
      if (container.current && Math.round(container.current.getBoundingClientRect().width) === geometry.width) measuredWidth.current = true;
      return;
    }
    previousWidth.current = geometry.width;
    const firstMeasurement = !measuredWidth.current;
    measuredWidth.current = true;
    const anchor = widthAnchor.current;
    widthAnchor.current = null;
    virtualizer.measure();
    // ResizeObserver can deliver the new DOM width before this geometry state
    // commits. measure() then clears those fresh internal measurements, while
    // unchanged nodes produce no second observer entry. Re-measure the small
    // mounted range now so its natural-flow block and virtual sizer agree.
    for (const element of virtualizer.elementsCache.values())
      if (element.isConnected) virtualizer.measureElement(element);
    // Do not replace the parent's initial restore/jump command with offset 0
    // merely because the first layout established the actual content width.
    if (firstMeasurement) return;
    if (anchor && !anchor.pinned) {
      const index = keys.indexOf(anchor.key);
      const target = virtualizer.getOffsetForIndex(index >= 0 ? index : anchor.index, "start");
      if (target) virtualizer.scrollToOffset(target[0] + anchor.within, {behavior: "instant"});
    }
  }, [geometry.width, virtualizer]);
  useLayoutEffect(() => {
    for (let index = 0; index < keys.length; index++) {
      const cached = memory.sizes.get(keys[index]);
      if (!cached || cached.version === versions[index]) continue;
      const element = virtualizer.elementsCache.get(keys[index]);
      if (element?.isConnected) virtualizer.measureElement(element);
      else {
        memory.sizes.delete(keys[index]);
        virtualizer.resizeItem(index, estimateSize(index));
      }
    }
  }, [keys, versions, memory, virtualizer]);
  useLayoutEffect(() => {
    if (!scrollControlRef) return;
    const control: ChatTranscriptScrollControl = {cancelPendingScroll, scrollToEnd: () => {
      if (pendingScroll.current?.offset !== undefined) cancelPendingScroll();
      pendingScroll.current = {};
      if (widthAnchor.current) widthAnchor.current.pinned = true;
      flushScroll();
      const last = keys.at(-1);
      const measured = last ? memory.sizes.get(last) : undefined;
      return !pendingScroll.current && !!last && !!virtualizer.elementsCache.get(last)?.isConnected &&
        !!measured && measured.version === versions.at(-1) && measured.width === geometryRef.current.width;
    }, scrollToOffset: (offset, options) => {
      scrollIntent.setFollowing(false);
      cancelPendingScroll();
      pendingScroll.current = {offset, ...options};
      flushScroll();
    }};
    scrollControlRef.current = control;
    return () => {if (scrollControlRef.current === control) scrollControlRef.current = null;};
  }, [scrollControlRef, flushScroll, cancelPendingScroll, keys, versions, memory, scrollIntent, virtualizer]);
  // The parent may restore before the virtualizer's first measured range exists.
  // Fulfil that explicit command once layout is ready; never invent an end jump
  // when the parent restored a reader's historical position instead.
  useLayoutEffect(() => {flushScroll();});
  useEffect(() => {
    const keep = new Set(keys);
    for (const key of memory.sizes.keys()) if (!keep.has(key)) memory.sizes.delete(key);
    for (const key of memory.estimates.keys()) if (!keep.has(key)) memory.estimates.delete(key);
  }, [keys, memory]);
  const items = virtualizer.getVirtualItems();
  return <div ref={container} className="virtual-chat-transcript" style={{height: virtualizer.getTotalSize()}} data-virtual-count={count}>
    <div className="virtual-chat-block" style={{transform: `translateY(${(items[0]?.start || geometry.margin) - geometry.margin}px)`}}>
      {items.map(item => {
        const index = item.index;
        const previous = turns[index - 1];
        const gap = !!previous && index < turns.length && !finalTurnMessage(previous, statusFor(index - 1));
        return <div key={item.key} ref={virtualizer.measureElement} data-index={index} data-turn-id={keys[index]}
          className={`virtual-chat-row${gap ? " has-leading-gap" : ""}`}>
          {index < turns.length ? renderTurn(index) : <TurnError text={sendFailure!} />}
        </div>;
      })}
    </div>
  </div>;
}
function attachedResult(message: AgentMessage) {
  if (message.role !== "tool" || !["attach_file", "generate_image"].includes(message.toolName || "")) return null;
  try {
    const value = JSON.parse(message.content);
    const id = typeof value?.artifactId === "string" && artifactId(`hstudio-artifact:${value.artifactId}`);
    return id && typeof value.fileName === "string" && typeof value.mimeType === "string"
      ? {id, fileName: value.fileName as string, mimeType: value.mimeType as string,
        sizeBytes: Number.isFinite(value.sizeBytes) ? Number(value.sizeBytes) : undefined}
      : null;
  } catch {
    return null;
  }
}
const Turn = memo(function Turn({
  turn,
  status,
  workingLabel,
  activeWork,
  imageGeneration,
  failure,
  onCopy,
  onReplace,
  children,
  baseline,
  toolIcons,
}: {
  turn: ChatTurn;
  status: string;
  workingLabel: string;
  activeWork?: ActiveWork | null;
  imageGeneration?: ImageGenerationProgress;
  failure?: string | null;
  onCopy: (text: string) => void;
  onReplace?: (message: AgentMessage, edit: boolean) => void;
  children?: ReactNode;
  baseline: ReadonlyMap<string, {content: boolean; reasoning: boolean}>;
  toolIcons?: Record<string, string>;
}) {
  const active = agentIsWorking(status);
  const liveMessage = active ? [...turn.messages].reverse().find(message => message.role === "assistant") : undefined;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!active || !turn.user?.turnStartedAtMs) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [active, turn.user?.turnStartedAtMs]);
  const final = finalTurnMessage(turn, status);
  const attachments = new Map(turn.messages.map(attachedResult).filter(attachment => attachment !== null)
    .map(attachment => [attachment.id, attachment]));
  const elapsed =
    active && turn.user?.turnStartedAtMs != null
      ? now - turn.user.turnStartedAtMs
      : turn.user?.turnDurationMs;
  const label = active
    ? "Working"
    : status === "cancelled"
    ? "Stopped"
    : status === "error"
    ? "Failed"
    : status === "interrupted"
    ? "Work interrupted"
    : "Worked";
  const heading = `${label}${
    elapsed != null
      ? `${
          active || status === "idle" ? " for" : " after"
        } ${formatWorkDuration(elapsed)}`
      : active
      ? "…"
      : ""
  }`;
  const hasWork = turn.messages.some(
    (message) => message.role !== "prompt_read" && (message !== final || !!message.reasoning)
  );
  // Prefill is transient request telemetry, not a completed work step. It can
  // recur after tool calls and must not split reasoning/tool activity groups.
  const promptIndex = turn.messages.map(message => message.role).lastIndexOf("prompt_read");
  const prompt = turn.messages[promptIndex]?.promptProgress;
  const loadingPrompt = status === "running" && prompt?.status === "reading" &&
    !turn.messages.slice(promptIndex + 1).some(message => message.role !== "assistant" ||
      !!message.content.trim() || !!message.reasoning || !!message.toolCalls?.length);
  const results = new Map(
    turn.messages
      .filter((message) => message.role === "tool" && message.toolCallId)
      .map((message) => [message.toolCallId, message])
  );
  const callIds = new Set(
    turn.messages.flatMap(
      (message) => message.toolCalls?.map((call) => call.id) || []
    )
  );
  const pendingCalls = turn.messages.flatMap(message => message.toolCalls || []).filter(call => !results.has(call.id));
  const workingCallId = status === "running" && (!activeWork || activeWork.kind === "tool")
    ? activeWork?.callId || (workingLabel === "Preparing a tool call" ? pendingCalls.at(-1)?.id : pendingCalls[0]?.id)
    : undefined;
  const reasoningWorking = status === "running" && (activeWork?.kind === "reasoning" || (!activeWork && !pendingCalls.length && !!liveMessage?.reasoning && !liveMessage.content));
  const flow: ReactNode[] = [];
  let steps: {id: string; node: ReactNode; title: string; category: string; categoryKey: string; unconfirmed?: boolean; working: boolean; icon?: ReactNode}[] = [];
  const flushSteps = (closed: boolean) => {
    if (!steps.length) return;
    const batch = steps;
    steps = [];
    if (batch.length === 1) { flow.push(batch[0].node); return; }
    const current = batch.find(step => step.working) || batch.find(step => step.id === activeWork?.callId) || batch.find(step => step.id === pendingCalls[0]?.id) || batch.at(-1)!;
    const categories = new Map<string, {label: string; unconfirmed: boolean}>();
    for (const step of batch) {
      const previous = categories.get(step.categoryKey);
      categories.set(step.categoryKey, {label: step.category, unconfirmed: !!step.unconfirmed || !!previous?.unconfirmed});
    }
    const summary = closed ? [...categories.values()].map((category, index) => {
      const label = index === 0 ? category.label : category.label.charAt(0).toLowerCase() + category.label.slice(1);
      return `${label}${category.unconfirmed ? " · No confirmed result" : ""}`;
    }).join(", ") : current.title;
    flow.push(<Disclosure key={`group:${batch[0].id}`} stateKey={`${turn.id}:group:${batch[0].id}`} className="agent-work-detail agent-work-group"
      shimmer={!closed && batch.some(step => step.working)}
      summary={<>{!closed && current.icon ? current.icon : <Icon name="layers" />}<span className="agent-work-group-title">{summary}</span></>}>
      <div className="agent-work-group-items">{batch.map(step => step.node)}</div>
    </Disclosure>);
  };
  for (const message of turn.messages) {
    if (message.role === "prompt_read") {
      continue;
    }
    if (message.role === "model_load") {
      flushSteps(true);
      const loading = message.modelLoadStatus === "loading" && active;
      const label = message.modelLoadStatus === "ready" ? `${message.content} ready`
        : message.modelLoadStatus === "failed" ? `Failed to load ${message.content}`
        : !loading ? `Loading ${message.content} interrupted` : `Loading ${message.content}${modelLoadSuffix(message.modelLoadProgress, message.modelLoadStage)}`;
      const percent = loading ? loadPercent(message.modelLoadProgress) : undefined;
      const suffix = percent === undefined ? "" : ` ${percent}%`;
      flow.push(<div key={message.id} className={`agent-model-load-step${loading ? " is-loading" : ""}`} role="status" aria-label={label}>
        <Icon name={loading ? "memory" : message.modelLoadStatus === "ready" ? "check" : "alert"}/><span className={suffix ? "has-load-percent" : undefined}>{suffix ? <>
          <span className="native-load-label">{label.slice(0,-suffix.length)}</span><span className="native-load-percent">{percent}%</span>
        </> : label}</span>
      </div>);
      continue;
    }
    if (message.role === "compaction") {
      flushSteps(true);
      flow.push(<CompactionStep key={message.id} stateKey={`${turn.id}:compaction:${message.id}`} message={message} active={active} onCopy={onCopy} />);
      continue;
    }
    if (message.role === "tool") {
      if (!callIds.has(message.toolCallId || "")) steps.push({id: message.id, title: humanTool(message.toolName || "Tool result"), category: toolCategory(message.toolName || ""), categoryKey: message.toolName || "tool", working: false,
        node: <Disclosure stateKey={`${turn.id}:orphan:${message.id}`} lazy={message.content.length > LAZY_DETAIL_LENGTH} key={message.id} className="agent-work-detail" summary={<><Icon name="terminal" /><span>{humanTool(message.toolName || "Tool result")}</span></>}><pre>{message.content}</pre></Disclosure>});
      continue;
    }
    if (message.reasoning) {
      const working = reasoningWorking && message === liveMessage;
      const label = working ? "Reasoning" : "Reasoned";
      const preview = reasoningSummary(message.reasoning);
      steps.push({id: `${message.id}:reasoning`, title: `${label} · ${preview}`, category: "Reasoned", categoryKey: "reasoning", working,
        node: <Disclosure stateKey={`${turn.id}:reasoning:${message.id}`} lazy={message.reasoning.length > LAZY_DETAIL_LENGTH} key={`${message.id}:reasoning`} className="agent-reasoning agent-work-detail" shimmer={working}
          summary={<span className="agent-reasoning-summary"><span className="agent-reasoning-title">{label}</span><span className="agent-reasoning-preview"> · {preview}</span></span>}>
          <ChatMarkdown text={message.reasoning} onCopy={onCopy} streaming={working} animateInitial={!baseline.get(message.id)?.reasoning} />
        </Disclosure>});
    }
    if (message.content.trim()) {
      flushSteps(true);
      if (message !== final) flow.push(<article key={`${message.id}:content`} className="agent-message assistant agent-commentary">
        <ChatMarkdown text={message.content} onCopy={onCopy} streaming={message === liveMessage} animateInitial={!baseline.get(message.id)?.content} />
      </article>);
    }
    for (const call of message.toolCalls || []) {
      const result = results.get(call.id);
      const presentation = toolPresentation(call, result, active);
      steps.push({id: call.id, title: presentation.label, category: toolCategory(call.name), categoryKey: call.name, unconfirmed: !result, working: !result && call.id === workingCallId, icon: <ToolIcon call={call} snapshots={toolIcons}/>,
        node: <ToolStep key={call.id} stateKey={`${turn.id}:tool:${call.id}`} call={call} result={result} presentation={presentation} working={call.id === workingCallId} toolIcons={toolIcons} />});
    }
  }
  flushSteps(!active);
  if (loadingPrompt) {
    const percent = prompt.total > 0 ? Math.min(100, Math.floor(100 * prompt.processed / prompt.total)) : null;
    flow.push(<div key="prompt-loading" className="agent-model-load-step agent-prompt-loading is-loading" role="status">
      <Spinner/><span>Loading{percent === null ? "" : ` ${percent}%`}</span>
    </div>);
  }
  return (
    <div className={`agent-turn${final ? "" : " has-no-final"}`} data-turn-id={turn.id}>
      {turn.user && <Message message={turn.user} onCopy={onCopy} onReplace={onReplace} />}
      {(active || hasWork || elapsed != null) && (
        <Disclosure
          stateKey={`${turn.id}:work`}
          className="agent-turn-work"
          shimmer={status === "running"}
          open={active || (status !== "idle" && status !== "cancelled")}
          summary={
            <>
              <span>{heading}</span>
              {active && (
                <span className="agent-turn-live">
                  <i className="agent-pulse" />
                  {workingLabel !== "Working" ? workingLabel : null}
                </span>
              )}
            </>
          }
        >
          <div className="agent-work-flow">
            {flow}
          </div>
        </Disclosure>
      )}
      {children}
      {active && imageGeneration && (
        <div className="agent-turn-final has-work">
          <ImageGenerationPreview progress={imageGeneration} />
        </div>
      )}
      {final && (
        <div
          className={
            hasWork || elapsed != null
              ? "agent-turn-final has-work"
              : "agent-turn-final"
          }
        >
          <Message message={final} onCopy={onCopy} extraAttachments={[...attachments.values()]} />
        </div>
      )}
      {!final && attachments.size > 0 && <div className="agent-message-attachments">
        {[...attachments.values()].map(attachment => <ChatArtifact key={attachment.id} {...attachment} />)}
      </div>}
      {status === "cancelled" ? (
        <TurnError neutral text="Conversazione interrotta dall'utente" />
      ) : failure && <TurnError text={failure} />}
    </div>
  );
}, (previous, next) => {
  const {turn: before, toolIcons: beforeIcons, ...previousProps} = previous;
  const {turn: after, toolIcons: afterIcons, ...nextProps} = next;
  return Object.keys(previousProps).every(key => {
    const prop = key as keyof typeof previousProps;
    return previousProps[prop] === nextProps[prop];
  }) && before.user === after.user
    && before.messages.length === after.messages.length
    && before.messages.every((message, index) => message === after.messages[index])
    && (beforeIcons === afterIcons || (
      Object.keys(beforeIcons || {}).length === Object.keys(afterIcons || {}).length
      && Object.entries(beforeIcons || {}).every(([id, icon]) => afterIcons?.[id] === icon)
    ));
});
function ImageGenerationPreview({progress}: {progress: ImageGenerationProgress}) {
  const {width, height, percent, previewPng, stage, stagePercent, loadingPart} = progress;
  // Keep the preview independent of output resolution, with a 256px short side.
  // max-width still lets it shrink proportionally on a narrow chat viewport.
  const displayWidth = 256 * width / Math.min(width, height);
  const loadingPercent = stage === "loadingModel" ? loadPercent(stagePercent) : undefined;
  const part = loadingPercent !== undefined && Number.isSafeInteger(loadingPart) && loadingPart! > 0 ? ` · Part ${loadingPart}` : "";
  const phase = stage ? ({loadingModel:loadingPercent === undefined ? "Loading model" : `Loading weights${part}`,encodingPrompt:"Encoding prompt",generating:"Generating",decoding:"Decoding image"} as const)[stage]
    : percent === 0 ? "Preparing image" : percent === 100 ? "Finalizing image" : null;
  const shownPercent = stage === "loadingModel" ? loadingPercent
    : stage === "encodingPrompt" || stage === "decoding" || !stage && percent === 0 ? undefined : loadPercent(percent);
  return <div
    className={`chat-image-generation${previewPng ? " has-preview" : ""}`}
    style={{width: displayWidth, aspectRatio: `${width} / ${height}`}}
    role="progressbar" aria-label="Generating image" aria-valuenow={shownPercent}
    aria-valuetext={phase ? `${phase}${shownPercent === undefined ? "" : ` · ${shownPercent}%`}` : undefined}
  >
    {previewPng && <img src={`data:image/png;base64,${previewPng}`} alt="" />}
    <span>{shownPercent === undefined ? <Spinner/> : `${shownPercent}%`}{phase && <small>{phase}</small>}</span>
  </div>;
}
function CompactionStep({message, active, onCopy, stateKey}: {message: AgentMessage; active: boolean; onCopy: (text: string) => void; stateKey?: string}) {
  const running = message.compactionStatus === "running" && active;
  const failed = message.compactionStatus === "failed";
  const label = failed ? "Compaction failed" : message.compactionStatus === "cancelled" ? "Compaction stopped" : message.compactionStatus === "running" ? "Compacting conversation" : "Conversation compacted";
  return <Disclosure
    stateKey={stateKey}
    lazy={message.content.length > LAZY_DETAIL_LENGTH}
    className={`agent-work-detail agent-compaction${failed ? " is-error" : ""}`}
    shimmer={running}
    open={failed}
    summary={<><Icon name={failed ? "alert" : "layers"} /><span>{label}{running ? " · This could take a few minutes" : ""}</span></>}
  >
    {failed ? <p>{message.content}</p> : <ChatMarkdown text={message.content} onCopy={onCopy} />}
  </Disclosure>;
}
function TurnError({text, neutral = false}: {text: string; neutral?: boolean}) {
  return <div className={`agent-turn-error${neutral ? " is-neutral" : ""}`} role={neutral ? "status" : "alert"}>
    <Icon name={neutral ? "stop" : "alert"} />
    <div>{text}</div>
  </div>;
}
function ToolStep({
  call,
  result,
  presentation,
  working,
  toolIcons,
  stateKey,
}: {
  call: AgentToolCall;
  result?: AgentMessage;
  presentation: ReturnType<typeof toolPresentation>;
  working: boolean;
  toolIcons?: Record<string, string>;
  stateKey?: string;
}) {
  const {error, label} = presentation;
  return (
    <Disclosure
      stateKey={stateKey}
      lazy={call.arguments.length + (result?.content.length || 0) > LAZY_DETAIL_LENGTH}
      className={`agent-work-detail agent-tool-step${error ? " is-error" : ""}`}
      shimmer={!result && working}
      summary={
        <>
          <ToolIcon call={call} snapshots={toolIcons}/>
          <span className="agent-tool-summary">
            {label}
          </span>
          {!result && working && <i className="agent-pulse" />}
        </>
      }
    >
      <ToolDetails argumentsText={call.arguments} resultText={result?.content} />
    </Disclosure>
  );
}
function ToolDetails({argumentsText, resultText}: {argumentsText: string; resultText?: string}) {
  return <div className="agent-tool-detail">
    <span>Arguments</span>
    <pre>{pretty(argumentsText)}</pre>
    {resultText !== undefined && <>
      <span>Result</span>
      <pre>{pretty(resultText)}</pre>
    </>}
  </div>;
}
function toolPresentation(call: AgentToolCall, result: AgentMessage | undefined, active: boolean) {
  let error = false;
  if (result) {
    try {
      const value = JSON.parse(result.content);
      error =
        !!value?.error || value?.isError === true ||
        (call.name === "shell" &&
          typeof value?.exitCode === "number" &&
          value.exitCode !== 0);
    } catch {
      /* Plain tool output. */
    }
  }
  return {error, label: workflowToolLabel(call, error ? "failed" : result ? "completed" : active ? "working" : "unconfirmed")};
}

function toolCategory(name: string): string {
  if (name === "attach_file") return "Attached files";
  return ({shell: "Ran commands", read_file: "Read files", write_file: "Wrote files", edit_file: "Edited files", list_files: "Listed files", search_files: "Searched files", search_project_chats: "Searched project chats", search_web: "Searched the web", fetch_url: "Opened pages", load_skill: "Loaded skills", search_skills: "Found skills", import_skill: "Imported skills", install_skill: "Installed skills", search_skill_marketplace: "Searched skill marketplaces", generate_image: "Generated images", search_integrations: "Found plugins", list_integration_tools: "Found plugin tools", call_integration_tool: "Used plugins", request_integration_setup: "Requested plugin setup"} as Record<string, string>)[name] || humanTool(name);
}
function reasoningSummary(text: string): string {
  // One clipped line. The full reasoning would be laid out again on every update.
  return (
    text.slice(0, 1024)
      .replace(/```[^\n]*\n?/g, " ")
      .replace(/!?(?:\[([^\]]+)\])\([^)]*\)/g, "$1")
      .replace(/^[\s#>*_`~-]+/, "")
      .replace(/[*_`]/g, "")
      .replace(/\s+/g, " ")
      .trim() || "…"
  );
}
function pretty(value: string): string {
  try {
    return JSON.stringify(JSON.parse(value), null, 2);
  } catch {
    return value;
  }
}
function Message({
  message,
  onCopy,
  onReplace,
  extraAttachments = [],
}: {
  message: AgentMessage;
  onCopy: (text: string) => void;
  onReplace?: (message: AgentMessage, edit: boolean) => void;
  extraAttachments?: MessageArtifactReference[];
}) {
  const parsed = useMemo(() => messageArtifacts(message.content), [message.content]);
  const files = new Map([...parsed.artifacts, ...extraAttachments, ...(message.attachments || [])].map(item => [item.id, item]));
  const fileCards = files.size > 0 && <div className="agent-message-attachments">{[...files.values()].map(attachment => <ChatArtifact key={attachment.id} {...attachment}/>)}</div>;
  const sentAt =
    message.createdAtMs ??
    (message.role === "user" ? message.turnStartedAtMs : undefined);
  const date = sentAt != null ? new Date(sentAt) : null;
  const validDate = date && Number.isFinite(date.getTime()) ? date : null;
  const body = (
    <article
      className={`agent-message ${message.role}${!parsed.content ? " is-attachment-only" : ""}`}
    >
      {parsed.content && (
        <ChatMarkdown text={parsed.content} onCopy={onCopy} />
      )}
      {message.role !== "user" && fileCards}
      {(message.content || files.size) ? (
        <div className="agent-message-actions">
          {message.content && <Button
            small
            icon="copy"
            ariaLabel={
              message.role === "user" ? "Copy your message" : "Copy response"
            }
            title="Copy message"
            onClick={() => onCopy(message.content)}
          />}
          {onReplace && <>
            <Button small icon="edit" ariaLabel="Edit your message" title="Edit message" onClick={() => onReplace(message, true)} />
            <Button small icon="refresh" ariaLabel="Regenerate response" title="Regenerate response" onClick={() => onReplace(message, false)} />
          </>}
          {validDate && (
            <time
              className="agent-message-time"
              dateTime={validDate.toISOString()}
              title={validDate.toLocaleString(undefined, {
                dateStyle: "full",
                timeStyle: "long",
              })}
            >
              {validDate.toLocaleString(undefined, {
                dateStyle: "medium",
                timeStyle: "short",
              })}
            </time>
          )}
          {message.tokensPerSecond != null && <span className="agent-message-time" title="Generation speed">
            · {message.tokensPerSecond.toLocaleString(undefined, {maximumFractionDigits: 1})} tok/s
          </span>}
        </div>
      ) : null}
    </article>
  );
  return message.role === "user" ? <div className="agent-user-message-wrap">{fileCards}{body}</div> : body;
}
