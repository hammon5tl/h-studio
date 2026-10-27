import { describe, expect, it } from "vitest";
import {
  bootStartupBlockedReason,
  DESKTOP_STARTUP_FIELDS,
  hasDesktopStartupDraft,
  runnerControlState,
} from "./runnerControls";
import { DEFAULT_SETTINGS } from "./bridge";
import type { AppSnapshot } from "./types";

const runner = (state: string, active = false): AppSnapshot["runner"] => ({
  state,
  active,
  endpoint: "http://127.0.0.1:8082/v1",
  version: null,
  pid: null,
  latencyMs: null,
  error: state === "error" ? "The inference engine exited" : null,
  runtimePath: null,
});

describe("runner service controls", () => {
  it("keeps a live service stoppable after its inference engine fails", () => {
    expect(runnerControlState(runner("error"), { active: true })).toEqual({
      running: true,
      runnerReady: false,
      transitioning: false,
    });
  });

  it("keeps Stop available before a restarting service opens its control channel", () => {
    expect(runnerControlState(runner("stopped"), { active: true })).toEqual({
      running: true,
      runnerReady: false,
      transitioning: false,
    });
    expect(runnerControlState(null, { active: true }).running).toBe(true);
  });

  it("returns to Start only when both the service and engine have stopped", () => {
    expect(runnerControlState(runner("error"), { active: false }).running).toBe(false);
    expect(runnerControlState(runner("ready", true), { active: false }).running).toBe(true);
    expect(runnerControlState(runner("stopped"), { active: false }).running).toBe(false);
    expect(runnerControlState(runner("stopping", true), { active: true }).transitioning).toBe(true);
  });
});

const startup = {
  native: true,
  settingsReady: true,
  service: { supported: true, reason: null },
  checking: false,
  error: null,
  running: false,
  transitioning: false,
  busy: false,
};

describe("boot startup controls", () => {
  it("allows explicit installation when the ordinary runner is stopped", () => {
    expect(bootStartupBlockedReason(startup)).toBeUndefined();
    expect(runnerControlState(runner("stopped"), null).running).toBe(false);
  });

  it("prevents replacing an active runner or one changing state", () => {
    for (const state of [
      { running: true },
      { transitioning: true },
      { running: true, transitioning: true },
    ]) {
      expect(bootStartupBlockedReason({ ...startup, ...state })).toMatch(/Stop the runner/);
    }
    expect(bootStartupBlockedReason({ ...startup, busy: true })).toMatch(/Wait/);
  });

  it("protects unsaved desktop startup choices from the immediate boot override", () => {
    const saved = { ...DEFAULT_SETTINGS };
    for (const field of DESKTOP_STARTUP_FIELDS) {
      const draft = { ...saved, [field]: !saved[field] };
      expect(bootStartupBlockedReason({
        ...startup,
        startupDirty: hasDesktopStartupDraft(saved, draft),
      })).toBe("Save or cancel startup changes first.");
    }
    expect(bootStartupBlockedReason({
      ...startup,
      startupDirty: hasDesktopStartupDraft(saved, { ...saved }),
    })).toBeUndefined();
  });

  it("keeps boot mode available with unrelated unsaved settings", () => {
    const saved = { ...DEFAULT_SETTINGS };
    const draft = {
      ...saved,
      contextSize: saved.contextSize * 2,
      downloadDirectory: "/tmp/new-models",
      lanAccess: { ...saved.lanAccess, enabled: !saved.lanAccess.enabled },
    };
    expect(bootStartupBlockedReason({
      ...startup,
      startupDirty: hasDesktopStartupDraft(saved, draft),
    })).toBeUndefined();
  });

  it("limits failed service discovery to the boot switch", () => {
    expect(bootStartupBlockedReason({ ...startup, service: null, error: "Service query failed" }))
      .toBe("Service query failed");
    expect(bootStartupBlockedReason({ ...startup, service: null, checking: true }))
      .toMatch(/Checking/);
    // Neither a missing service nor its failed query invents a running runner.
    expect(runnerControlState(runner("stopped"), null)).toEqual({
      running: false,
      runnerReady: false,
      transitioning: false,
    });
  });
});
