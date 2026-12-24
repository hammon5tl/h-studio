import { afterEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { api } from "./bridge";
import { advanceRemoteChatSession, chatResponse, copyText, enableRemoteChatTransport, remoteChatCall, remoteChatLimitation } from "./remoteChatTransport";

vi.mock("@tauri-apps/api/core", () => ({invoke: vi.fn(), Channel: class {}}));
afterEach(() => vi.unstubAllGlobals());
describe("remote chat transport", () => {
  it("rejects desktop administration before making an HTTP request", async () => {
    const fetch = vi.fn(); vi.stubGlobal("fetch", fetch);
    for (const command of ["save_settings", "install_system_service", "choose_agent_directory", "chat_remote_pairing", "setup_tailscale", "tailscale_setup_status"])
      await expect(remoteChatCall(command)).rejects.toThrow("desktop app");
    expect(fetch).not.toHaveBeenCalled();
  });
  it("sends chat arguments using only the same-origin paired cookie", async () => {
    const fetch = vi.fn().mockResolvedValue(new Response(JSON.stringify({id: "chat-1"})));
    vi.stubGlobal("fetch", fetch);
    expect(await remoteChatCall("agent_session", {id: "chat-1"})).toEqual({id: "chat-1"});
    expect(fetch).toHaveBeenCalledWith("/chat/api/agent_session", {
      method: "POST", credentials: "same-origin", headers: {"Content-Type": "application/json"}, body: '{"id":"chat-1"}',
    });
  });
  it("requests pairing again after revocation instead of exposing an HTML or JSON error", async () => {
    const dispatchEvent = vi.fn(); vi.stubGlobal("window", {dispatchEvent});
    await expect(chatResponse(new Response('{"error":"Unauthorized"}', {status: 401}))).rejects.toThrow("Pair this device again");
    expect(dispatchEvent.mock.calls[0][0].type).toBe("h-studio-chat-auth-required");
  });
  it("does not revoke a newly paired session when an older request returns unauthorized", async () => {
    const dispatchEvent = vi.fn(); vi.stubGlobal("window", {dispatchEvent});
    let release!: (response: Response) => void;
    vi.stubGlobal("fetch", vi.fn(() => new Promise<Response>(resolve => { release = resolve; })));
    const pending = remoteChatCall("agent_session", {id: "chat-1"});
    advanceRemoteChatSession();
    release(new Response(null, {status: 401}));
    await expect(pending).rejects.toThrow("Pair this device again");
    expect(dispatchEvent).not.toHaveBeenCalled();
    await expect(chatResponse(new Response(null, {status: 401}))).rejects.toThrow("Pair this device again");
    expect(dispatchEvent).toHaveBeenCalledOnce();
  });
  it("preserves a host tool or validation error, and handles successful void commands", async () => {
    await expect(chatResponse(new Response('{"error":"Project folder does not exist"}', {status: 400}))).rejects.toThrow("Project folder does not exist");
    await expect(chatResponse(new Response(null, {status: 204}))).resolves.toBeUndefined();
    await expect(chatResponse(new Response("null"))).resolves.toBeNull();
  });
  it("routes a blocking host storage failure to the unavailable page instead of treating it as a chat result", async () => {
    const dispatchEvent = vi.fn(); vi.stubGlobal("window", {dispatchEvent});
    const issue = {title: "Chat storage is unavailable", message: "Restore write access on TEST-HOST.", guideUrl: "https://help.ubuntu.com/stable/ubuntu-help/nautilus-file-properties-permissions.html", hostName: "TEST-HOST"};
    await expect(chatResponse(new Response(JSON.stringify({unavailable: issue})))).rejects.toThrow(issue.message);
    expect(dispatchEvent).toHaveBeenCalledOnce();
    expect(dispatchEvent.mock.calls[0][0].type).toBe("h-studio-chat-unavailable");
    expect(dispatchEvent.mock.calls[0][0].detail).toEqual(issue);
  });
  it("never renders unsafe guide links from an error response", () => {
    for (const guideUrl of ["javascript:alert(1)", "file:///etc/passwd", "https://user:password@example.com/"]) {
      expect(remoteChatLimitation({unavailable: {title: "Unavailable", message: "Locked", guideUrl}})?.guideUrl).toBeNull();
    }
    expect(remoteChatLimitation({unavailable: {title: null, message: "Locked"}})).toBeNull();
    expect(remoteChatLimitation({settings: {}})).toBeNull();
  });
  it("can copy from an HTTP LAN page without the secure clipboard API", async () => {
    vi.stubGlobal("navigator", {});
    const field = {value: "", style: {cssText: ""}, select: vi.fn(), remove: vi.fn()};
    const appendChild = vi.fn(), execCommand = vi.fn().mockReturnValue(true);
    vi.stubGlobal("document", {createElement: () => field, body: {appendChild}, execCommand});
    await copyText("http://192.168.1.42:8084/chat");
    expect(field.value).toBe("http://192.168.1.42:8084/chat");
    expect(field.select).toHaveBeenCalledOnce(); expect(execCommand).toHaveBeenCalledWith("copy"); expect(field.remove).toHaveBeenCalledOnce();
  });
  it("names the turn to replace on the desktop and in the shared chat, and leaves other sends alone", async () => {
    vi.stubGlobal("window", {__TAURI_INTERNALS__: {}});
    await api.agentSend("chat", "Edited", undefined, "latest");
    expect(invoke).toHaveBeenLastCalledWith("agent_send", {id: "chat", text: "Edited", replace: "latest"});
    const fetch = vi.fn().mockImplementation(async () => new Response('"run"')); vi.stubGlobal("fetch", fetch);
    enableRemoteChatTransport();
    await api.agentSend("chat", "Edited", undefined, "latest");
    await api.agentSend("chat", "Hello");
    expect(fetch.mock.calls.map(call => call[1].body)).toEqual([
      '{"id":"chat","text":"Edited","replace":"latest"}', '{"id":"chat","text":"Hello"}']);
  });
});
