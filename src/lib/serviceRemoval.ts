import type { SystemServiceStatus } from "./types";

/** Remaining private references can be retried after the native runner is gone. */
export function serviceRemovalAllowsDesktopRunner(
  status: Pick<SystemServiceStatus, "installed" | "mode" | "active" | "enabled" | "warning">,
): boolean {
  if (status.active || status.enabled) return false;
  if (!status.installed) return true;
  return status.mode === "desktop" && !!status.warning;
}
