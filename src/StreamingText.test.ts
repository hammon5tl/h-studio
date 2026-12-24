import { describe, expect, it } from "vitest";
import type { Element, Root } from "hast";
import { appendStreamText, rehypeStreamingText, type StreamState } from "./StreamingText";
const initial = (): StreamState => ({text:"Already visible", nextId:2, segments:[{id:1,text:"Already visible",born:0,fade:false}]});
describe("incremental text fades", () => {
  it("animates only appended text and preserves previous chunk identity", () => {
    const first = appendStreamText(initial(), "Already visible and new", true, 100);
    expect(first.segments.map(chunk => [chunk.text, chunk.fade])).toEqual([["Already visible",false],[" and new",true]]);
    const second = appendStreamText(first, "Already visible and new text", true, 200);
    expect(second.segments[1]).toBe(first.segments[1]);
    expect(appendStreamText(second, second.text, true, 250)).toBe(second);
  });
  it("keeps the DOM bounded by merging settled chunks without changing copy text", () => {
    let state = initial();
    for(let i=0;i<100;i++) state=appendStreamText(state,state.text+" word",true,1000+i*120);
    expect(state.segments.length).toBeLessThanOrEqual(5);
    expect(state.segments.map(chunk=>chunk.text).join("")).toBe(state.text);
  });
  it("fades only the newest leaves of a long code block", () => {
    const tree: Root = {type:"root", children:Array.from({length:500}, (_, i) => ({type:"text", value:`token ${i}`}))};
    rehypeStreamingText()(tree);
    const fading = tree.children.map(child => (child as Element).tagName === "span");
    expect(fading.lastIndexOf(false)).toBeGreaterThan(400);
    expect(fading.at(-1)).toBe(true);
  });
  it("does not replay a whole paragraph when Markdown corrects its structure", () => {
    const replacement=appendStreamText(initial(),"A revised Markdown leaf",true,100);
    expect(replacement.segments.every(chunk=>!chunk.fade)).toBe(true);
    expect(appendStreamText(initial(),"Already visible done",false,100).segments.every(chunk=>!chunk.fade)).toBe(true);
  });
});
