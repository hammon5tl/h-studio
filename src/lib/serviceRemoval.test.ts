import { describe, expect, it } from "vitest";
import { serviceRemovalAllowsDesktopRunner } from "./serviceRemoval";
import type { SystemServiceStatus } from "./types";

const pending: SystemServiceStatus = {
  supported: true,
  setupRequired: false,
  installed: true,
  controlReady: false,
  enabled: false,
  active: false,
  mode: "desktop",
  reason: null,
  warning: "The system service was removed. Its private account profile is in use; retry cleanup later. Models and data are preserved.",
};

describe("service removal results", () => {
  it("returns to the ordinary runner while preserving a retryable cleanup warning", () => {
    expect(serviceRemovalAllowsDesktopRunner(pending)).toBe(true);
    expect(pending.warning).toBeTruthy();
    expect(pending.installed).toBe(true); // Keep the cleanup action available.
    expect(serviceRemovalAllowsDesktopRunner({ ...pending, installed: false, warning: null })).toBe(true);
  });

  it("never treats a remaining active or enabled native service as removed", () => {
    expect(serviceRemovalAllowsDesktopRunner({ ...pending, active: true })).toBe(false);
    expect(serviceRemovalAllowsDesktopRunner({ ...pending, enabled: true })).toBe(false);
    expect(serviceRemovalAllowsDesktopRunner({ ...pending, mode: "service" })).toBe(false);
  });

  it("does not infer pending cleanup from unavailable controls alone", () => {
    expect(serviceRemovalAllowsDesktopRunner({ ...pending, warning: null })).toBe(false);
  });
});
