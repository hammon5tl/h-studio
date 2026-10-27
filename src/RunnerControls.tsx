import type { AppSnapshot, SystemServiceStatus } from "./lib/types";
import { runnerControlState } from "./lib/runnerControls";
import { Icon } from "./icons";
import { Button, ControlHint } from "./ui";

/** One control surface for the runner, regardless of its process owner. */
export function RunnerControls({
  runner,
  service,
  native,
  busy = false,
  operation,
  blockedReason,
  onToggle,
  onRefresh,
}: {
  runner: AppSnapshot["runner"] | null | undefined;
  service: Pick<SystemServiceStatus, "active"> | null | undefined;
  native: boolean;
  busy?: boolean;
  operation?: "starting" | "stopping" | null;
  blockedReason?: string;
  onToggle: () => void;
  onRefresh: () => void;
}) {
  const { running, runnerReady, transitioning } = runnerControlState(runner, service);
  const state = runner?.state || "checking";
  const isStopping = operation
    ? operation === "stopping"
    : state === "stopping" || (busy && running && !["starting", "loading"].includes(state));
  const changing = busy || transitioning;
  const status = !native
    ? "Browser preview"
    : changing
      ? isStopping ? "Stopping" : state === "loading" ? "Loading" : "Starting"
      : runnerReady
        ? "Online"
        : state === "error"
          ? "Error"
          : running
            ? "Running"
            : state === "checking"
              ? "Checking"
              : "Stopped";
  const action = changing ? `${status}…` : running ? "Stop" : "Start";
  const reason = !native
    ? "Open the desktop app to control the runner."
    : changing
      ? "The runner is changing state."
      : blockedReason;
  return (
    <div className="runner-controls" role="group" aria-label="Runner controls">
      <div
        className={`runner-control-status ${runnerReady && !changing ? "online" : state === "error" ? "error" : ""}`}
        role="status"
        aria-live="polite"
      >
        <span className={`dot ${runnerReady && !changing ? "" : state === "error" ? "red" : "gray"}`} />
        <span className="runner-control-label">Runner</span>
        <strong>{status}</strong>
      </div>
      <Button
        small
        icon={running ? "stop" : "play"}
        variant={running || changing ? "" : "primary"}
        busy={changing}
        disabled={!!reason}
        disabledReason={reason}
        onClick={onToggle}
        ariaLabel={changing ? `${status} runner` : running ? "Stop runner" : "Start runner"}
      >
        {action}
      </Button>
      <ControlHint reason={native ? "Refresh runner status" : "Status is available in the desktop app."}>
        <button
          type="button"
          className="icon-button runner-control-refresh"
          onClick={onRefresh}
          disabled={!native}
          aria-label="Refresh runner status"
        >
          <Icon name="refresh" />
        </button>
      </ControlHint>
    </div>
  );
}
