import type { AppSnapshot, SystemServiceStatus } from "./types";

/** Service ownership survives a failed engine or an unavailable control channel. */
export function runnerControlState(
  runner: AppSnapshot["runner"] | null | undefined,
  service: Pick<SystemServiceStatus, "active"> | null | undefined,
) {
  const readyState = ["running", "ready"].includes(runner?.state || "");
  const running = !!((runner?.active ?? readyState) || service?.active);
  return {
    running,
    runnerReady: running && readyState,
    transitioning: ["starting", "loading", "stopping"].includes(runner?.state || ""),
  };
}

/** A system-service probe controls boot setup only, never ordinary inference. */
export function bootStartupBlockedReason({
  native,
  settingsReady,
  service,
  checking,
  error,
  running,
  transitioning,
  busy,
  environmentReason,
}: {
  native: boolean;
  settingsReady: boolean;
  service: Pick<SystemServiceStatus, "supported" | "reason"> | null;
  checking: boolean;
  error: string | null;
  running: boolean;
  transitioning: boolean;
  busy: boolean;
  environmentReason?: string;
}): string | undefined {
  if (!native) return "Open the desktop app to configure startup before login.";
  if (running || transitioning)
    return "Stop the runner before changing startup before login.";
  if (busy) return "Wait for the current runner or settings operation to finish.";
  if (!settingsReady) return "Settings are loading.";
  if (!service) return checking
    ? "Checking system service availability."
    : error || "Check system service availability before changing startup before login.";
  if (error) return error;
  if (!service.supported)
    return service.reason || "Startup before login is unavailable on this system.";
  return environmentReason;
}
