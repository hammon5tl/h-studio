import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ChatTranscript } from "./ChatTranscript";
import type { ActiveWork, AgentSession } from "./lib/agent";
const session = (status: string): AgentSession =>
  ({
    id: "chat",
    status,
    messages: [
      {
        id: "u",
        role: "user",
        content: "Check files",
        turnStartedAtMs: 1,
        turnDurationMs: 12000,
      },
      {
        id: "a",
        role: "assistant",
        content: "Checking files.",
        toolCalls: [
          { id: "c", name: "shell", arguments: '{"command":"npm test"}' },
        ],
      },
      {
        id: "t",
        role: "tool",
        toolCallId: "c",
        toolName: "shell",
        content: '{"exitCode":1,"stderr":"Test failed"}',
      },
      { id: "f", role: "assistant", content: "## Final answer" },
    ],
  } as AgentSession);
describe("generated image results", () => {
  const id = "8eea3f50-0fe6-4071-b843-5fc5e868d366";
  const render = (final?: string, artifactId = id, reattached = false) => {
    const chat = session("idle");
    chat.messages = [chat.messages[0],
      {id: "image-call", role: "assistant", content: "", toolCalls: [{id: "image", name: "generate_image", arguments: '{"prompt":"A mountain"}'}]},
      {id: "image-result", role: "tool", toolName: "generate_image", toolCallId: "image", content: JSON.stringify({artifactId, fileName: "mountain.png", mimeType: "image/png", sizeBytes: 1024})},
      ...(reattached ? [
        {id:"reattach-call",role:"assistant",content:"",toolCalls:[{id:"reattach",name:"attach_file",arguments:JSON.stringify({path:`hstudio-artifact:${id}`})}]},
        {id:"reattach-result",role:"tool",toolName:"attach_file",toolCallId:"reattach",content:JSON.stringify({artifactId, fileName:"mountain.png", mimeType:"image/png", sizeBytes:1024,attached:true,alreadyAttached:true})},
      ] : []),
      ...(final === undefined ? [] : [{id: "final", role: "assistant" as const, content: final}])];
    return renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Working", onCopy: () => {}}));
  };

  it("renders a generated image outside the work region even if the model omits its URL", () => {
    for (const final of [undefined, "Here is your image."]) {
      const html = render(final);
      expect(html).toContain('aria-label="Preview mountain.png"');
      expect(html).toContain('aria-label="Download mountain.png"');
      expect(html.indexOf('aria-label="Preview mountain.png"')).toBeGreaterThan(html.indexOf("Generated image"));
    }
  });

  it("deduplicates a generated image also referenced in the final response", () => {
    const html = render(`Here is your image.\n\n![Mountain](hstudio-artifact:${id})`);
    expect(html.match(/aria-label="Preview mountain.png"/g)).toHaveLength(1);
  });

  it("ignores invalid generated artifact IDs", () => {
    expect(render("Generation failed.", "invalid")).not.toContain('aria-label="Preview mountain.png"');
  });
  it("keeps one visible attachment when a text model reuses its generated artifact", () => {
    const html = render("Here is your image.", id, true);
    expect(html.match(/aria-label="Preview mountain.png"/g)).toHaveLength(1);
    expect(html).not.toContain("Attach file failed");
  });
});
describe("image generation preview layout", () => {
  it("shows the engine phase without inventing sampling progress", () => {
    const chat = session("running"); chat.messages = [chat.messages[0]];
    for (const [stage, label] of [["loadingModel","Loading model"], ["encodingPrompt","Encoding prompt"], ["generating","Generating"], ["decoding","Decoding image"]] as const) {
      chat.imageGeneration = {width:512,height:384,percent:stage === "decoding" ? 100 : 0,stage};
      const html = renderToStaticMarkup(createElement(ChatTranscript,{session:chat,workingLabel:"Working",onCopy:()=>{}}));
      expect(html).toContain(`<small>${label}</small>`);
      if (stage === "generating") expect(html).toContain('aria-valuenow="0"');
      else expect(html).not.toContain("aria-valuenow=");
    }
  });
  it("shows loading counters separately from sampling and clears them in unknown phases", () => {
    const chat = session("running"); chat.messages = [chat.messages[0]];
    chat.imageGeneration = {width:512,height:384,percent:0,stage:"loadingModel",stagePercent:42,loadingPart:2};
    const render=()=>renderToStaticMarkup(createElement(ChatTranscript,{session:chat,workingLabel:"Working",onCopy:()=>{}}));
    expect(render()).toContain('aria-valuenow="42"');
    expect(render()).toContain("Loading weights · Part 2");
    chat.imageGeneration.stage="encodingPrompt";
    expect(render()).not.toContain("aria-valuenow=");
    expect(render()).not.toContain("42%");
    expect(render()).toContain("Encoding prompt");
  });
  it("keeps a 256px short side across output resolutions and orientations", () => {
    for (const [width, height, previewWidth] of [[256,256,256], [1024,1024,256], [512,256,512], [256,512,256], [512,384,1024/3]]) {
      const chat = session("running");
      chat.messages = [chat.messages[0]];
      chat.imageGeneration = {width, height, percent: 20};
      const html = renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Working", onCopy: () => {}}));
      expect(html).toContain(`width:${previewWidth}px;aspect-ratio:${width} / ${height}`);
      expect(html).toContain('aria-label="Generating image"');
    }
  });
});
describe("compact work transcript", () => {
  it("keeps model loading as a standalone non-expandable delimiter", () => {
    const chat=session("running");
    chat.messages.splice(1,0,{id:"load",role:"model_load",content:"Qwen",modelLoadStatus:"loading"});
    const html=renderToStaticMarkup(createElement(ChatTranscript,{session:chat,workingLabel:"Loading model",onCopy:()=>{}}));
    expect(html).toContain("Loading Qwen");
    const marker=html.match(/<div class="agent-model-load-step[^]*?<\/div>/)?.[0];
    expect(marker).toBeDefined();expect(marker).not.toContain("<button");expect(marker).not.toContain("disclosure");
    chat.messages[1].modelLoadProgress=42;
    expect(renderToStaticMarkup(createElement(ChatTranscript,{session:chat,workingLabel:"Loading model",onCopy:()=>{}}))).toContain("Loading Qwen 42%");
    chat.messages[1].modelLoadStage="projector";
    expect(renderToStaticMarkup(createElement(ChatTranscript,{session:chat,workingLabel:"Loading model",onCopy:()=>{}}))).toContain("Loading Qwen · Vision projector 42%");
    chat.status="idle";chat.messages[1].modelLoadStatus="ready";
    expect(renderToStaticMarkup(createElement(ChatTranscript,{session:chat,workingLabel:"Working",onCopy:()=>{}}))).toContain("Qwen ready");
  });
  it("closes completed work and leaves the final Markdown answer outside it", () => {
    const html = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: session("idle"),
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect(html).toContain('agent-turn-work" data-expanded="false"');
    expect(html).toContain("Worked for 12s");
    expect(html).toContain("agent-turn-final has-work");
    expect(html).toContain("<h2>Final answer</h2>");
    expect((html.match(/agent-tool-step/g) || []).length).toBe(1);
    expect(html).toContain("Shell failed");
  });
  it("does not present partial error/cancelled text as a final answer", () => {
    for (const status of ["cancelled", "error", "interrupted"]) {
      const html = renderToStaticMarkup(
        createElement(ChatTranscript, {
          session: session(status),
          workingLabel: "Working",
          onCopy: () => {},
        })
      );
      expect(html).not.toContain('class="agent-turn-final');
      expect(html).not.toContain("Worked for");
    }
  });
  it("keeps an approval outside the collapsible work region", () => {
    const html = renderToStaticMarkup(
      createElement(
        ChatTranscript,
        {
          session: session("approval"),
          workingLabel: "Waiting for approval",
          onCopy: () => {},
        },
        createElement("section", { "data-approval": "visible" }, "Allow once")
      )
    );
    expect(html).toMatch(
      /<\/div><\/div><\/div><\/div><section data-approval="visible">Allow once<\/section>/
    );
  });
  it("places actual sent dates beside the user and response copy controls", () => {
    const chat = session("idle");
    const userDate = new Date("2026-10-29T17:38:03.000Z");
    const replyDate = new Date("2026-10-29T17:38:15.000Z");
    chat.messages[0].createdAtMs = userDate.getTime();
    chat.messages[3].createdAtMs = replyDate.getTime();
    const html = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: chat,
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect((html.match(/class="agent-message-time"/g) || []).length).toBe(2);
    for (const date of [userDate, replyDate]) {
      expect(html).toContain(`dateTime="${date.toISOString()}"`);
      expect(html).toContain(
        date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })
      );
    }
    expect(html).toMatch(
      /aria-label="Copy your message"[^]*?<time class="agent-message-time"/
    );
    expect(html).toMatch(
      /aria-label="Copy response"[^]*?<time class="agent-message-time"/
    );
  });
  it("uses a recorded user turn time for older chats without inventing reply dates", () => {
    const chat = session("idle");
    const html = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: chat,
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect((html.match(/class="agent-message-time"/g) || []).length).toBe(1);
    expect(html).toContain('dateTime="1970-01-01T00:00:00.001Z"');
    delete chat.messages[0].turnStartedAtMs;
    chat.messages[3].createdAtMs = Number.MAX_VALUE;
    const undated = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: chat,
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect(undated).not.toContain("agent-message-time");
  });
});

function renderWork(status: string, work: ActiveWork, complete = false) {
  const session = {
    id: "chat", status,
    messages: [
      {id: "user", role: "user", content: "Work"},
      {id: "assistant", role: "assistant", content: "", reasoning: "Inspect the file", toolCalls: [
        {id: "first", name: "write_file", arguments: '{"path":"first.txt"}'},
        {id: "second", name: "shell", arguments: '{"command":"test"}'},
      ]},
      ...(complete ? [{id: "result", role: "tool", toolCallId: "first", content: "Done"}] : []),
    ],
  } as AgentSession;
  return renderToStaticMarkup(createElement(ChatTranscript, {session, workingLabel: "Working", activeWork: work, onCopy: () => {}}));
}
const shines = (html: string) => html.match(/class="disclosure-shine"/g)?.length || 0;

describe("active work shine", () => {
  it("highlights the running tool alone rather than every pending call", () => {
    const html = renderWork("running", {kind: "tool", callId: "first"});
    expect(shines(html)).toBe(3); // turn, compact group and executing tool
    expect(html).toContain('class="agent-work-group-title">Writing first.txt</span>');
    expect(html).not.toContain('class="agent-work-group-title">Running test</span>');
    expect(shines(renderWork("running", {kind: "tool", callId: "first"}, true))).toBe(1);
  });
  it("moves from reasoning to response and pauses during approvals or completion", () => {
    expect(shines(renderWork("running", {kind: "reasoning"}))).toBe(3);
    expect(shines(renderWork("running", {kind: "response"}))).toBe(1);
    expect(shines(renderWork("approval", {kind: "tool", callId: "first"}))).toBe(0);
    expect(shines(renderWork("idle", {kind: "reasoning"}))).toBe(0);
  });
});

describe("in-flow context compaction", () => {
  const render = (status: string, compactionStatus: "running" | "completed" | "failed" | "cancelled", content = "## Work state\nKeep the original task") => {
    const chat = session(status);
    chat.messages.splice(3, 0, {id: "compact", role: "compaction", content, compactionStatus});
    return renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Compacting conversation", onCopy: () => {}}));
  };
  it("shows active compaction in the work flow and stops shining when complete", () => {
    const running = render("running", "running");
    expect(running).toContain("Compacting conversation · This could take a few minutes");
    expect(running).toContain('agent-work-detail agent-compaction" data-expanded="false"');
    expect(shines(running)).toBe(2);
    const completed = render("idle", "completed");
    expect(completed).toContain("Conversation compacted");
    expect(completed).not.toContain("This could take a few minutes");
    expect(completed).toContain('agent-work-detail agent-compaction" data-expanded="false"');
    expect(completed).toContain("<h2>Work state</h2>");
    expect(shines(completed)).toBe(0);
    expect(completed.indexOf("Conversation compacted")).toBeLessThan(completed.indexOf('class="agent-turn-final'));
    expect(completed.match(/class="agent-turn-final/g)).toHaveLength(1);
  });
  it("opens a failed compaction with escaped error text", () => {
    const html = render("error", "failed", "Summary failed: <script>alert(1)</script>");
    expect(html).toContain("Compaction failed");
    expect(html).toContain('agent-work-detail agent-compaction is-error" data-expanded="true"');
    expect(html).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(html).not.toContain("<script>");
    expect(shines(html)).toBe(0);
  });
  it("shows a cancelled compaction as stopped without an error or shimmer", () => {
    const html = render("cancelled", "cancelled", "Compaction was stopped");
    expect(html).toContain("Compaction stopped");
    expect(html).toContain('agent-work-detail agent-compaction" data-expanded="false"');
    expect(html).not.toContain("agent-compaction is-error");
    expect(html).not.toContain('role="alert"');
    expect(shines(html)).toBe(0);
  });
  it("keeps compaction history within its original turn after resuming", () => {
    const chat = session("idle");
    chat.messages.splice(3, 0, {id: "compact", role: "compaction", content: "Saved progress", compactionStatus: "completed"});
    chat.messages.push({id: "next", role: "user", content: "Next task"}, {id: "done", role: "assistant", content: "Done"});
    const html = renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Working", onCopy: () => {}}));
    expect(html.indexOf("Conversation compacted")).toBeLessThan(html.indexOf("Next task"));
    expect(html).toContain("Saved progress");
    expect(html.match(/class="agent-turn-final/g)).toHaveLength(2);
  });
});


describe("replacing the latest turn", () => {
  const render = (chat: AgentSession, onReplace?: () => void) => renderToStaticMarkup(
    createElement(ChatTranscript, {session: chat, workingLabel: "Working", onCopy: () => {}, onReplace}));
  it("is offered once, after the latest turn has finished, next to its generation speed", () => {
    const chat = session("idle");
    chat.messages.push({id: "u2", role: "user", content: "And now?"}, {id: "f2", role: "assistant", content: "Done", tokensPerSecond: 42});
    const count = (label: string) => renderToStaticMarkup(createElement(ChatTranscript,
      {session: {...chat}, workingLabel: "Working", onCopy: () => {}, onReplace: () => {}})).split(label).length - 1;
    expect(count('aria-label="Edit your message"')).toBe(1);
    expect(count('aria-label="Regenerate response"')).toBe(1);
    expect(count("42 tok/s")).toBe(1);
    chat.status = "running";
    expect(count('aria-label="Regenerate response"')).toBe(0);
  });
  it("can retry a failed or stopped turn, but never interrupts one that is working", () => {
    for (const [status, offered] of [["error", true], ["cancelled", true], ["interrupted", true],
      ["running", false], ["approval", false], ["awaiting_approval", false]] as const) {
      const html = render(session(status), () => {});
      expect(html.includes('aria-label="Edit your message"'), status).toBe(offered);
      expect(html.includes('aria-label="Regenerate response"'), status).toBe(offered);
    }
  });
  it("belongs to the latest message, even when that one has only files", () => {
    const chat = session("idle");
    chat.messages.push({id: "u2", role: "user", content: "", attachments: [
      {id: "8eea3f50-0fe6-4071-b843-5fc5e868d366", fileName: "notes.txt", mimeType: "text/plain", sizeBytes: 5}]},
      {id: "f2", role: "assistant", content: "Read it"});
    const html = render(chat, () => {});
    expect(html.indexOf('aria-label="Regenerate response"')).toBeGreaterThan(html.indexOf("Final answer"));
    expect(html.indexOf('aria-label="Regenerate response"')).toBeLessThan(html.indexOf("Read it"));
  });
  it("shows neither the actions nor a speed that the chat cannot offer", () => {
    const html = render(session("idle"));
    for (const missing of ["Edit your message", "Regenerate response", "tok/s"]) expect(html).not.toContain(missing);
  });
});
describe("chat failures in the transcript", () => {
  const render = (chat: AgentSession, failure?: string) => renderToStaticMarkup(
    createElement(ChatTranscript, {session: chat, failure, workingLabel: "Working", onCopy: () => {}}));
  it("keeps the latest failure visible outside collapsible work, including old sessions", () => {
    const chat = session("error"); chat.lastError = "Provider disconnected";
    const html = render(chat);
    expect(html).toContain('class="agent-turn-error" role="alert"');
    expect(html).toContain("Provider disconnected");
    expect(html.indexOf("Provider disconnected")).toBeGreaterThan(html.indexOf("Final answer"));
  });
  it("retains a previous turn's error after a successful follow-up", () => {
    const chat = session("idle");
    chat.messages[0].turnStatus = "error";
    chat.messages[0].turnError = "Earlier provider failure";
    chat.messages.push({id:"next", role:"user", content:"Try again"}, {id:"done", role:"assistant", content:"Success"});
    const html = render(chat);
    expect(html).toContain("Earlier provider failure");
    expect(html.indexOf("Earlier provider failure")).toBeLessThan(html.indexOf("Try again"));
    expect(html).toContain("Success");
  });
  it("shows an output limit after reasoning even when no answer was produced", () => {
    const error = "The model reached its output token limit while reasoning. This turn is incomplete.";
    const chat = session("error");
    chat.lastError = error;
    chat.messages = [
      {...chat.messages[0], turnStatus: "error", turnError: error},
      {id: "limited", role: "assistant", content: "", reasoning: "Inspecting the available files"},
    ];
    const html = render(chat);
    expect(html).toContain("Failed after 12s");
    expect(html).toContain('agent-turn-work" data-expanded="true"');
    expect(html).toContain("Inspecting the available files");
    expect(html).toContain('class="agent-turn-error" role="alert"');
    expect(html.indexOf(error)).toBeGreaterThan(html.indexOf("Inspecting the available files"));
    expect(html).not.toContain('class="agent-turn-final');
    expect(html.match(/This turn is incomplete/g)).toHaveLength(1);
  });
  it.each([
    "The model reached its output token limit. This turn is incomplete.",
    "This turn exceeds the model context budget. Use a larger context.",
  ])("keeps a saved limit failure in its turn after a successful follow-up: %s", error => {
    const chat = session("idle");
    chat.messages = [
      {...chat.messages[0], turnStatus: "error", turnError: error},
      {id: "limited", role: "assistant", content: "A partial response", reasoning: "Initial work"},
      {id: "next", role: "user", content: "Continue", turnStatus: "idle"},
      {id: "done", role: "assistant", content: "The completed response"},
    ];
    const html = render(chat);
    expect(html).toContain(error);
    expect(html.indexOf(error)).toBeLessThan(html.indexOf("Continue"));
    expect(html.match(/class="agent-turn-final/g)).toHaveLength(1);
    expect(html).toMatch(/class="agent-turn-final[^]*The completed response/);
    expect(html).toContain("Failed after 12s");
  });
  it("shows send failures with no messages and does not treat cancellation as an error", () => {
    const empty = session("idle"); empty.messages = [];
    expect(render(empty, "Unable to send")).toContain("Unable to send");
    empty.sendError = "Saved send failure";
    expect(render(empty)).toContain("Saved send failure");
    const cancelled = session("cancelled"); cancelled.lastError = "Cancelled";
    expect(render(cancelled)).not.toContain('class="agent-turn-error"');
  });
  it("keeps user interruption as a neutral status in the turn after a follow-up", () => {
    const chat = session("cancelled");
    const notice = "Conversazione interrotta dall&#x27;utente";
    const current = render(chat);
    expect(current).toContain('class="agent-turn-error is-neutral" role="status"');
    expect(current).toContain(notice);
    expect(current).not.toContain('role="alert"');
    chat.messages[0].turnStatus = "cancelled";
    chat.messages.push({id:"next", role:"user", content:"Continue"}, {id:"done", role:"assistant", content:"Completed"});
    chat.status = "idle";
    const history = render(chat);
    expect(history.match(/Conversazione interrotta/g)).toHaveLength(1);
    expect(history.indexOf(notice)).toBeLessThan(history.indexOf("Continue"));
    expect(history).toContain("Completed");
  });
});


describe("consecutive work groups", () => {
  const chat = (status = "running") => ({id:"group-chat", status, messages:[
    {id:"u", role:"user", content:"Build a file"},
    {id:"intro", role:"assistant", content:"Creating a file.", toolCalls:[{id:"write",name:"write_file",arguments:'{"path":"long.txt"}'}]},
    {id:"written",role:"tool",toolCallId:"write",content:'{"written":true}'},
    {id:"read1",role:"assistant",content:"",toolCalls:[{id:"r1",name:"read_file",arguments:'{"path":"long.txt"}'}]},
    {id:"result1",role:"tool",toolCallId:"r1",content:"First chunk"},
    {id:"read2",role:"assistant",content:"",toolCalls:[{id:"r2",name:"read_file",arguments:'{"path":"next.txt"}'}]},
  ]} as AgentSession);
  const render = (value: AgentSession) => renderToStaticMarkup(createElement(ChatTranscript,{session:value,workingLabel:"Reading",activeWork:{kind:"tool",callId:"r2"},onCopy:()=>{}}));
  it("uses the active substep as the compact group's title and retains every detail", () => {
    const html=render(chat());
    expect(html).toContain('agent-work-group" data-expanded="false"');
    expect(html).toContain('class="agent-work-group-title">Reading next.txt</span>');
    expect(html.match(/agent-tool-step/g)).toHaveLength(3);
    expect(html).toContain("First chunk");
  });
  it("summarizes completed actions once a new commentary arrives, and separates following work", () => {
    const value=chat();
    value.messages.push({id:"result2",role:"tool",toolCallId:"r2",content:"Second chunk"},
      {id:"comment",role:"assistant",content:"The file is ready.",toolCalls:[{id:"shell1",name:"shell",arguments:'{"command":"wc long.txt"}'},{id:"shell2",name:"shell",arguments:'{"command":"cat long.txt"}'}]});
    const html=render(value);
    expect(html).toContain('class="agent-work-group-title">Wrote files, read files</span>');
    expect(html.match(/agent-work-group"/g)).toHaveLength(2);
    expect(html.indexOf("Wrote files, read files")).toBeLessThan(html.indexOf("The file is ready."));
    expect(html.indexOf("The file is ready.")).toBeLessThan(html.indexOf('class="agent-work-group-title">Running wc long.txt'));
  });
  it("closes the final activity batch on the final answer without claiming unconfirmed work succeeded", () => {
    const value=chat("idle");
    value.messages.push({id:"final",role:"assistant",content:"Finished."});
    const html=render(value);
    expect(html).toContain('class="agent-work-group-title">Wrote files, read files · No confirmed result</span>');
    expect(html).toContain('agent-turn-final has-work');
  });
  it("lists each type once even with repeated reasoning and commands", () => {
    const value=chat("idle");
    value.messages = [value.messages[0],
      {id:"reason1",role:"assistant",content:"",reasoning:"First thought",toolCalls:[{id:"s1",name:"shell",arguments:'{"command":"one"}'}]},
      {id:"done1",role:"tool",toolCallId:"s1",content:"Done"},
      {id:"reason2",role:"assistant",content:"",reasoning:"Second thought",toolCalls:[{id:"s2",name:"shell",arguments:'{"command":"two"}'}]},
      {id:"done2",role:"tool",toolCallId:"s2",content:"Done"},
      {id:"final",role:"assistant",content:"Finished."}];
    const html=render(value);
    expect(html).toContain('class="agent-work-group-title">Reasoned, ran commands</span>');
    expect(html.match(/agent-reasoning-title/g)).toHaveLength(2);
    expect(html.match(/agent-tool-step/g)).toHaveLength(2);
  });
  it("keeps compaction outside groups and uses it as a boundary on both sides", () => {
    const value=chat();
    value.messages.push({id:"result2",role:"tool",toolCallId:"r2",content:"Second chunk"},
      {id:"compact",role:"compaction",content:"Saved progress",compactionStatus:"completed"},
      {id:"after",role:"assistant",content:"",toolCalls:[{id:"s1",name:"shell",arguments:'{"command":"one"}'},{id:"s2",name:"shell",arguments:'{"command":"two"}'}]});
    const html=render(value);
    expect(html.match(/agent-work-group"/g)).toHaveLength(2);
    expect(html).toContain('class="agent-work-group-title">Wrote files, read files</span>');
    expect(html.indexOf("Conversation compacted")).toBeGreaterThan(html.indexOf("Wrote files, read files"));
    expect(html.indexOf("Conversation compacted")).toBeLessThan(html.indexOf('class="agent-work-group-title">Running one'));
  });
  it("keeps single steps ungrouped", () => {
    const value=chat(); value.messages=value.messages.slice(0,3);
    expect(render(value)).not.toContain('agent-work-group"');
  });
  it("prefixes reasoning previews with their actual running or completed state", () => {
    const running=renderWork("running",{kind:"reasoning"});
    expect(running).toContain('class="agent-reasoning-title">Reasoning</span>');
    expect(running).toContain('class="agent-reasoning-preview"> · Inspect the file</span>');
    const done=renderWork("idle",{kind:"reasoning"});
    expect(done).toContain('class="agent-reasoning-title">Reasoned</span>');
  });
});


describe("prompt evaluation steps", () => {
  it("shows real progress only while loading and removes completed evaluation rows", () => {
    const chat = session("running");
    chat.messages = [chat.messages[0],
      {id: "prompt", role: "prompt_read", content: "", promptProgress: {status: "reading", total: 100, cached: 20, processed: 50}},
      {id: "a", role: "assistant", content: ""}];
    let html = renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Loading", onCopy: () => {}}));
    expect(html).toContain("Loading 50%");
    expect(html).toContain('agent-prompt-loading is-loading" role="status"');
    expect(html).not.toContain("Read prompt");
    chat.status = "idle";
    chat.messages[1].promptProgress!.status = "completed";
    chat.messages[2].content = "Final answer";
    html = renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Working", onCopy: () => {}}));
    expect(html).not.toContain("agent-prompt-loading");
    expect(html).not.toContain("Read prompt");
    expect(html).toContain("Final answer");
  });
  it("does not leave stale loading indicators on failures, interruptions or resumed generation", () => {
    for (const status of ["error", "interrupted", "cancelled", "idle", "approval", "running"]) {
      const chat = session(status);
      chat.messages.splice(1, 0, {id: "prompt", role: "prompt_read", content: "", promptProgress: {status: "reading", total: 100, cached: 0, processed: 25}});
      const html = renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Working", onCopy: () => {}}));
      expect(html).not.toContain("agent-prompt-loading");
      expect(html).not.toContain("Read prompt");
    }
  });
  it("groups work across completed evaluations, including after tool results", () => {
    const chat = session("running");
    chat.messages = [chat.messages[0],
      {id: "a1", role: "assistant", content: "", reasoning: "Inspect files"},
      {id: "p1", role: "prompt_read", content: "", promptProgress: {status: "completed", total: 100, cached: 0, processed: 100}},
      {id: "a2", role: "assistant", content: "", toolCalls: [{id: "read", name: "read_file", arguments: '{"path":"file.txt"}'}]},
      {id: "t", role: "tool", toolCallId: "read", content: "File contents"},
      {id: "p2", role: "prompt_read", content: "", promptProgress: {status: "reading", total: 200, cached: 50, processed: 150}},
      {id: "a3", role: "assistant", content: ""}];
    const html = renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Loading", onCopy: () => {}}));
    expect(html.match(/agent-work-group"/g)).toHaveLength(1);
    expect(html).toContain("Loading 75%");
    expect(html.indexOf("Loading 75%")).toBeGreaterThan(html.indexOf("File contents"));
    expect(html).not.toContain("Read prompt");
  });
  it("does not invent a percentage when total tokens are unavailable", () => {
    const chat = session("running");
    chat.messages = [chat.messages[0], {id: "p", role: "prompt_read", content: "", promptProgress: {status: "reading", total: 0, cached: 0, processed: 0}}];
    const html = renderToStaticMarkup(createElement(ChatTranscript, {session: chat, workingLabel: "Loading", onCopy: () => {}}));
    expect(html).toContain('agent-prompt-loading');
    expect(html).not.toMatch(/Loading \(\d+%\)/);
  });
});
