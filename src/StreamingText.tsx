import { createContext, useContext, useState, type ComponentPropsWithoutRef } from "react";
import type { Element, Root, RootContent, Text } from "hast";

export const StreamingContext = createContext({ live: false, animateNewNodes: false });
type Segment = { id: number; text: string; born: number; fade: boolean };
export type StreamState = { text: string; nextId: number; segments: Segment[] };
const FADE_WINDOW = 360;

/** Settle old chunks into one node; appending must not animate the prefix again. */
export function appendStreamText(state: StreamState, text: string, live: boolean, now: number): StreamState {
  if (text === state.text) return state;
  if (!text.startsWith(state.text))
    return { text, nextId: state.nextId + 1, segments: [{ id: 0, text, born: now, fade: false }] };
  const settled = state.segments.filter(segment => !segment.fade || now - segment.born >= FADE_WINDOW);
  const recent = state.segments.filter(segment => segment.fade && now - segment.born < FADE_WINDOW);
  return {
    text, nextId: state.nextId + 1,
    segments: [
      ...(settled.length ? [{ id: 0, text: settled.map(segment => segment.text).join(""), born: 0, fade: false }] : []),
      ...recent,
      { id: state.nextId, text: text.slice(state.text.length), born: now, fade: live },
    ],
  };
}

function StreamingText({ text }: { text: string }) {
  const { live, animateNewNodes } = useContext(StreamingContext);
  const [state, setState] = useState<StreamState>(() => ({
    text, nextId: 2, segments: [{ id: 1, text, born: Date.now(), fade: live && animateNewNodes }],
  }));
  const current = appendStreamText(state, text, live, Date.now());
  if (current !== state) setState(current);
  return <>{current.segments.map(segment => <span key={segment.id} className={segment.fade ? "stream-text-fade" : undefined}>{segment.text}</span>)}</>;
}

/** Stable renderer identity preserves existing chunks during Markdown updates. */
export function StreamingSpan({ node, children, ...props }: ComponentPropsWithoutRef<"span"> & { node?: Element }) {
  if (node?.properties["data-stream-fade"])
    return <StreamingText text={String(children ?? "")} />;
  return <span {...props}>{children}</span>;
}

// Text is only appended, so older leaves have already faded in. Wrapping all of
// them gives every token of a long code block its own component.
const NEWEST_LEAVES = 64;

/** Wrap only text leaves; never modify source text, links, code or copy data. */
export function rehypeStreamingText() {
  return (tree: Root) => {
    const leaves: [Root | Element, number][] = [];
    function visit(parent: Root | Element) {
      parent.children.forEach((child: RootContent, index) => {
        if (child.type === "text" && child.value.trim()) leaves.push([parent, index]);
        if (child.type === "element") visit(child);
      });
    }
    visit(tree);
    for (const [parent, index] of leaves.slice(-NEWEST_LEAVES)) {
      const child = parent.children[index] as Text;
      parent.children[index] = { type: "element", tagName: "span", properties: { "data-stream-fade": true }, children: [child], position: child.position };
    }
  };
}
