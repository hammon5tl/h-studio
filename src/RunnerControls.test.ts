import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { AppSnapshot } from "./lib/types";
import { RunnerControls } from "./RunnerControls";
import App from "./App";

vi.mock("./lib/bridge", async (original) => ({
  ...await original<typeof import("./lib/bridge")>(),
  isNative: () => true,
}));

const runner = (state: string, active = false): AppSnapshot["runner"] => ({
  state, active,
  endpoint: "http://127.0.0.1:8082/v1",
  version: null, pid: null, latencyMs: null, error: null, runtimePath: null,
});
const controls = (state: string, active = false, busy = false) => renderToStaticMarkup(
  createElement(RunnerControls, {
    runner: runner(state, active), service: null, native: true, busy,
    onToggle: () => {}, onRefresh: () => {},
  }),
);

describe("runner header", () => {
  it("keeps the app accessible without any installed service", () => {
    const html = renderToStaticMarkup(createElement(App));
    expect(html).toContain('aria-label="Main navigation"');
    expect(html).toContain('aria-label="Start runner"');
    expect(html).not.toContain("Set up your runner");
    expect(html).not.toContain("Install runner service");
  });

  it("groups status, action and refresh in one header control", () => {
    const html = controls("stopped");
    expect(html).toContain('aria-label="Runner controls"');
    expect(html).toContain('aria-label="Start runner"');
    expect(html).toContain('aria-label="Refresh runner status"');
    expect(html).toContain("Stopped");
    expect(html).not.toContain("disabled");
    expect(controls("running", true)).toContain('aria-label="Stop runner"');
  });

  it("shows unavailable transition actions instead of another start", () => {
    for (const [state, active, label] of [
      ["starting", false, "Starting"],
      ["starting", true, "Starting"],
      ["loading", true, "Loading"],
      ["stopping", true, "Stopping"],
    ] as const) {
      const html = controls(state, active);
      expect(html).toContain(`aria-label="${label} runner"`);
      expect(html).toMatch(/disabled=""[^>]*aria-label=/);
      expect(html).toContain(`${label}…`);
    }
    expect(renderToStaticMarkup(createElement(RunnerControls, {
      runner: runner("stopped"), service: { active: true }, native: true,
      busy: true, operation: "starting", onToggle: () => {}, onRefresh: () => {},
    }))).toContain("Starting…");
    expect(controls("stopped", false, true)).toContain("Starting…");
    expect(controls("running", true, true)).toContain("Stopping…");
  });
});
