import { useCallback, useEffect, useRef, useState } from "react";
import { version } from "../package.json";
import appIcon from "../assets/icon.svg";
import { api, DEFAULT_SETTINGS, isNative } from "./lib/bridge";
import type {
  AppSnapshot,
  Settings,
  ScannedModel,
  ModelProfile,
  RemoteAccessStatus,
  LanAccessStatus,
  RemoteHealthCheck,
  SystemServiceStatus,
} from "./lib/types";
import { Icon, type IconName } from "./icons";
import {
  Badge,
  Button,
  ControlHint,
  Empty,
  Field,
  LockedSection,
  Modal,
  Notice,
  PageHeading,
  Panel,
  Select,
  Tooltip,
  Setting,
  StatCard,
  Switch,
  bytes,
  number,
  percentage,
  relativeTime,
} from "./ui";
import { Connections } from "./Connections";
import { Sessions } from "./Sessions";
import { Discover } from "./Discover";
import { ProfileEditor, newProfile, CONTEXT_PRESETS } from "./ProfileEditor";
import { RunnerControls } from "./RunnerControls";
import {
  bootStartupBlockedReason,
  DESKTOP_STARTUP_FIELDS as STARTUP_FIELDS,
  hasDesktopStartupDraft,
  runnerControlState,
} from "./lib/runnerControls";
import { serviceRemovalAllowsDesktopRunner } from "./lib/serviceRemoval";
import "./styles.css";
type Page =
  | "overview"
  | "library"
  | "discover"
  | "sessions"
  | "connections"
  | "settings";
type Toast = { id: number; text: string; error: boolean };
const NAV: { id: Page; label: string; icon: IconName }[] = [
  { id: "overview", label: "Overview", icon: "grid" },
  { id: "library", label: "Model library", icon: "folder" },
  { id: "discover", label: "Discover", icon: "compass" },
  { id: "sessions", label: "Activity", icon: "activity" },
  { id: "connections", label: "Connections", icon: "plug" },
];
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
function normalizedSettings(value: Settings): Settings {
  return {
    ...DEFAULT_SETTINGS,
    ...value,
    modelProfiles: value.modelProfiles || [],
    remoteAccess: { ...DEFAULT_SETTINGS.remoteAccess, ...value.remoteAccess },
    lanAccess: { ...DEFAULT_SETTINGS.lanAccess, ...value.lanAccess },
  };
}
export default function App() {
  const native = isNative();
  const [page, setPage] = useState<Page>("overview");
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const settingsRef = useRef(settings);
  const [settingsDraft, setSettingsDraft] =
    useState<Settings>(DEFAULT_SETTINGS);
  const settingsDraftRef = useRef(settingsDraft);
  settingsDraftRef.current = settingsDraft;
  const settingsDirty =
    JSON.stringify(settingsDraft) !== JSON.stringify(settings);
  const pendingNavigationRef = useRef<Page | null>(null);
  const [pendingNavigation, setPendingNavigation] = useState<Page | null>(null);
  pendingNavigationRef.current = pendingNavigation;
  const [settingsSaveError, setSettingsSaveError] = useState<string | null>(
    null,
  );
  const [creatingProfile, setCreatingProfile] = useState(false);
  const [profileModelPath, setProfileModelPath] = useState("");
  const [settingsReady, setSettingsReady] = useState(!native);
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [runnerOperation, setRunnerOperation] = useState<"starting" | "stopping" | null>(null);
  const pending = useRef(new Set<string>());
  const snapshotPending = useRef(false);
  const serviceStatusRequest = useRef(0);
  const healthEpoch = useRef(0);
  const [error, setError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [library, setLibrary] = useState<ScannedModel[]>([]);
  const [filter, setFilter] = useState("");
  const [detail, setDetail] = useState<ScannedModel | null>(null);
  const [confirmModelDelete, setConfirmModelDelete] = useState(false);
  const [editingProfile, setEditingProfile] = useState<ModelProfile | null>(
    null,
  );
  const [remoteStatus, setRemoteStatus] = useState<RemoteAccessStatus | null>(
    null,
  );
  const [lanStatus, setLanStatus] = useState<LanAccessStatus | null>(null);
  const automaticHealthSignatures = useRef<
    Partial<Record<"https" | "lan", string>>
  >({});
  const [accessHealth, setAccessHealth] = useState<
    Partial<Record<"https" | "lan", RemoteHealthCheck>>
  >({});
  const [serviceStatus, setServiceStatus] =
    useState<SystemServiceStatus | null>(null);
  const [serviceStatusChecking, setServiceStatusChecking] = useState(native);
  const [serviceStatusError, setServiceStatusError] = useState<string | null>(
    null,
  );
  const [confirmServiceRemoval, setConfirmServiceRemoval] = useState(false);
  const [serviceRemoving, setServiceRemoving] = useState(false);
  const [serviceRemovalError, setServiceRemovalError] = useState<string | null>(null);
  const [remoteKey, setRemoteKey] = useState<string | null>(null);
  const notify = useCallback((text: string, error = false) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-3), { id, text, error }]);
    window.setTimeout(
      () => setToasts((t) => t.filter((x) => x.id !== id)),
      6500,
    );
  }, []);
  const refresh = useCallback(async () => {
    if (!native || snapshotPending.current) return;
    snapshotPending.current = true;
    try {
      const next = await api.getSnapshot();
      setSnapshot(next);
      setLibrary(next.library || []);
      setError(null);
    } catch (e) {
      setError(message(e));
    } finally {
      snapshotPending.current = false;
    }
  }, [native]);
  const refreshServices = useCallback(async () => {
    if (!native) return;
    const request = ++serviceStatusRequest.current;
    setServiceStatusChecking(true);
    await Promise.allSettled([
      api.getRemoteAccess().then((value) => {
        if (request === serviceStatusRequest.current) setRemoteStatus(value);
      }),
      api
        .getSystemServiceStatus()
        .then((value) => {
          if (request !== serviceStatusRequest.current) return;
          setServiceStatus(value);
          setServiceStatusError(null);
        })
        .catch((error) => {
          if (request !== serviceStatusRequest.current) return;
          setServiceStatusError(message(error));
        })
        .finally(() => {
          if (request === serviceStatusRequest.current)
            setServiceStatusChecking(false);
        }),
      api.getLanAccess().then((value) => {
        if (request === serviceStatusRequest.current) setLanStatus(value);
      }),
    ]);
  }, [native]);
  const adoptSettings = (
    incoming: Settings,
    reset = false,
    submitted?: Settings,
    forceStartupValues = false,
  ) => {
    const saved = normalizedSettings(incoming);
    const previous = settingsRef.current;
    settingsRef.current = saved;
    setSettings(saved);
    const exposedPaths = new Set(
      saved.modelProfiles
        .filter((profile) => profile.enabled)
        .map((profile) => profile.modelPath),
    );
    setLibrary((files) =>
      files.map((file) => ({ ...file, exposed: exposedPaths.has(file.path) })),
    );
    setSettingsDraft((draft) => {
      if (reset) return saved;
      const dirty = Object.fromEntries(
        Object.entries(draft).filter(
          ([key, value]) =>
            !(
              forceStartupValues &&
              STARTUP_FIELDS.includes(key as (typeof STARTUP_FIELDS)[number])
            ) &&
            JSON.stringify(value) !==
              JSON.stringify((submitted || previous)[key as keyof Settings]),
        ),
      );
      return { ...saved, ...dirty };
    });
  };
  const uninstallService = async () => {
    if (
      JSON.stringify(settingsDraftRef.current) !== JSON.stringify(settingsRef.current) ||
      ["runner", "service", "settings"].some((key) => pending.current.has(key))
    ) return;
    pending.current.add("service");
    setBusy((value) => ({ ...value, service: true }));
    setServiceRemoving(true);
    setServiceRemovalError(null);
    ++serviceStatusRequest.current;
    setServiceStatusChecking(false);
    try {
      const status = await api.uninstallRunnerService();
      if (!serviceRemovalAllowsDesktopRunner(status))
        throw new Error(status.reason || status.warning || "The runner service is still installed. Try again.");
      let warning = status.warning || null;
      try {
        const updated = await api.getSettings();
        adoptSettings(updated, true);
      } catch (error) {
        warning = [
          warning,
          `The service was removed, but saved settings could not be refreshed: ${message(error)}`,
        ].filter(Boolean).join(" ");
      }
      ++serviceStatusRequest.current;
      setServiceStatus(status);
      setServiceStatusError(null);
      if (warning) notify(warning, true);
      setConfirmServiceRemoval(false);
      setDetail(null);
      setConfirmModelDelete(false);
      setEditingProfile(null);
      setCreatingProfile(false);
      setRemoteKey(null);
      healthEpoch.current++;
      automaticHealthSignatures.current = {};
      setAccessHealth({});
      void refresh();
    } catch (error) {
      setServiceRemovalError(message(error));
      void refresh();
    } finally {
      pending.current.delete("service");
      setBusy((value) => ({ ...value, service: false }));
      setServiceRemoving(false);
    }
  };
  useEffect(() => {
    if (!native) return;
    let active = true;
    api
      .getSettings()
      .then((s) => {
        if (active) {
          adoptSettings(s, true);
          setSettingsReady(true);
        }
      })
      .catch((e) => setError(message(e)));
    void refresh();
    void refreshServices();
    const timer = window.setInterval(() => void refresh(), 2500);
    const serviceTimer = window.setInterval(() => void refreshServices(), 5000);
    return () => {
      active = false;
      clearInterval(timer);
      clearInterval(serviceTimer);
    };
  }, [native, refresh, refreshServices]);
  useEffect(() => {
    if (page === "settings" || page === "connections") void refreshServices();
    if (page !== "settings") setRemoteKey(null);
  }, [page, refreshServices]);
  const action = async (
    key: string,
    fn: () => Promise<unknown>,
    success?: string,
  ) => {
    if (pending.current.has(key)) return;
    if (key === "settings" && pending.current.has("service")) {
      notify(
        "Wait for the boot startup update to finish before saving settings.",
        true,
      );
      return;
    }
    if (key === "runner") {
      setRunnerOperation(running ? "stopping" : "starting");
      healthEpoch.current++;
      automaticHealthSignatures.current = {};
      setAccessHealth({});
    }
    pending.current.add(key);
    setBusy((v) => ({ ...v, [key]: true }));
    try {
      await fn();
      if (success) notify(success);
      void refresh();
    } catch (e) {
      notify(message(e), true);
    } finally {
      // A failed engine start can leave its service alive and retrying. Refresh
      // its owner even on failure so Stop remains available in the app.
      if (key === "runner") {
        await refreshServices();
        setRunnerOperation(null);
      }
      pending.current.delete(key);
      setBusy((v) => ({ ...v, [key]: false }));
    }
  };
  const persist = async (next: Settings, reset = false) => {
    const saved = await api.saveSettings(next);
    adoptSettings(saved, false, reset ? next : undefined);
    return saved;
  };
  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      notify("Copied to clipboard.");
    } catch {
      notify("Clipboard unavailable. Select and copy the text manually.", true);
    }
  };
  const runner = snapshot?.runner;
  const { running, runnerReady, transitioning } = runnerControlState(
    runner,
    serviceStatus,
  );
  const runtimeLocked = running || transitioning || !!busy.runner || !!busy.service;
  useEffect(() => {
    healthEpoch.current++;
    automaticHealthSignatures.current = {};
    setAccessHealth({});
    void refreshServices();
  }, [running, runner?.pid, refreshServices]);
  const loaded =
    snapshot?.models.filter((m) => ["loaded", "running"].includes(m.state)) ||
    [];
  const activeModel = loaded[0];
  const gpu = snapshot?.system.gpu;
  const profiles = settings.modelProfiles;
  const enabledProfiles = profiles.filter((p) => p.enabled);
  const processing =
    snapshot?.slots.filter((s) =>
      ["processing", "generating", "busy"].includes(s.state),
    ) || [];
  const nativeReason =
    "Open the desktop app to access local files and the runner.";
  const loginStartupReason = import.meta.env.DEV
    ? "Login startup requires a stable local native build. Development mode depends on Vite and cannot start by itself at login. Build with npm run tauri -- build --no-bundle, then open that app to configure startup."
    : undefined;
  const bootLoginStartupReason =
    import.meta.env.DEV && !settings.runnerBeforeLogin && !settings.appAutostart
      ? "Configure desktop startup from a locally built native app. Development mode cannot register itself at login."
      : undefined;
  const bootStartupReason = bootStartupBlockedReason({
    native,
    settingsReady,
    service: serviceStatus,
    checking: serviceStatusChecking,
    error: serviceStatusError,
    running,
    transitioning,
    busy: !!busy.service || !!busy.settings || !!busy.runner,
    startupDirty: hasDesktopStartupDraft(settings, settingsDraft),
    environmentReason: bootLoginStartupReason,
  });
  const configReason = !settingsReady
    ? "Settings are loading."
    : busy.settings
      ? "A settings operation is in progress."
      : undefined;
  const serviceRemovalBlocked = settingsDirty
    ? "Save or cancel your unsaved settings before uninstalling the runner service."
    : !settingsReady
      ? "Settings are loading."
      : running
        ? "Stop the runner before removing its system service."
      : transitioning || !!busy.runner || !!busy.service || !!busy.settings
        ? "Wait for the current runner or settings operation to finish."
        : undefined;
  const downloadHistoryReason = snapshot?.downloadQueueError
    ? `Download history could not be loaded: ${snapshot.downloadQueueError}`
    : snapshot?.downloadQueueReady === false
      ? "Wait for the download history to finish loading before deleting model files."
      : undefined;
  const modelDeletionBlocked = !native
    ? "Model deletion requires the desktop app."
    : runtimeLocked
      ? "Stop the runner before deleting model files."
      : downloadHistoryReason;
  const showPage = (next: Page) => {
    setPage(next);
    pendingNavigationRef.current = null;
    setPendingNavigation(null);
    window.scrollTo(0, 0);
  };
  const navigate = (next: Page) => {
    if (next === page) return;
    if (page === "settings" && settingsDirty) {
      setSettingsSaveError(null);
      pendingNavigationRef.current = next;
      setPendingNavigation(next);
      return;
    }
    showPage(next);
  };
  const saveSettings = async (destination?: Page) => {
    if (pending.current.has("settings")) return;
    if (pending.current.has("service")) {
      setSettingsSaveError(
        "Wait for the boot startup update to finish before saving settings.",
      );
      return;
    }
    const submitted = {
      ...structuredClone(settingsDraftRef.current),
      runnerBeforeLogin: settingsRef.current.runnerBeforeLogin,
    };
    const previous = settingsRef.current;
    pending.current.add("settings");
    setBusy((value) => ({ ...value, settings: true }));
    setSettingsSaveError(null);
    try {
      const saved = await persist(submitted, true);
      void refreshServices();
      void refresh();
      notify("Settings saved.");
      setAccessHealth((current) => {
        const next = { ...current };
        if (
          JSON.stringify(previous.remoteAccess) !==
          JSON.stringify(saved.remoteAccess)
        )
          delete next.https;
        if (
          JSON.stringify(previous.lanAccess) !== JSON.stringify(saved.lanAccess)
        )
          delete next.lan;
        return next;
      });
      if (destination && pendingNavigationRef.current === destination) {
        if (
          JSON.stringify(settingsDraftRef.current) === JSON.stringify(submitted)
        )
          showPage(destination);
        else
          setSettingsSaveError(
            "Settings saved. Review the edits made during saving before leaving.",
          );
      }
    } catch (error) {
      setSettingsSaveError(message(error));
      notify(message(error), true);
    } finally {
      pending.current.delete("settings");
      setBusy((value) => ({ ...value, settings: false }));
    }
  };
  useEffect(() => {
    if (!settingsDirty) return;
    const guard = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", guard);
    return () => window.removeEventListener("beforeunload", guard);
  }, [settingsDirty]);
  const availableModels = library.filter(
    (model) => !model.isAuxiliary && !model.error,
  );
  const createProfile = (model: ScannedModel) => {
    const profile = newProfile(model, settings.contextSize);
    let suffix = 2;
    while (profiles.some((existing) => existing.apiAlias === profile.apiAlias))
      profile.apiAlias = `${model.id}-${suffix++}`;
    setCreatingProfile(false);
    setEditingProfile(profile);
  };
  const openProfilePicker = () => {
    setProfileModelPath(availableModels[0]?.path || "");
    setCreatingProfile(true);
  };
  const runnerAction = () =>
    void action(
      "runner",
      () => (running ? api.stopRunner() : api.startRunner()),
      running ? "Runner stopped." : "Runner started.",
    );
  const unlock = (
    <Button
      icon="stop"
      busy={!!busy.runner}
      disabled={transitioning || !!busy.service}
      disabledReason={
        transitioning
          ? "The runner is changing state."
          : "The boot startup setting is changing."
      }
      onClick={() =>
        void action("runner", () => api.stopRunner(), "Runner stopped.")
      }
    >
      Stop runner to edit
    </Button>
  );
  const lockProps = {
    locked: runtimeLocked,
    title: busy.service
      ? "Boot startup is changing"
      : "Runner configuration is locked",
    reason: busy.service
      ? "Wait for the boot startup update to finish. Other app sections remain available."
      : "Stop the runner before changing model files, API profiles or inference settings.",
    action: busy.service ? undefined : unlock,
  };
  const addFolders = () =>
    void action("settings", async () => {
      const paths = await api.chooseDirectories();
      if (!paths.length) return;
      await persist({
        ...settingsRef.current,
        modelDirectories: [
          ...new Set([...settingsRef.current.modelDirectories, ...paths]),
        ],
      });
      setLibrary(await api.scanModels());
    });
  const removeFolder = (path: string) =>
    void action("settings", async () => {
      await persist({
        ...settingsRef.current,
        modelDirectories: settingsRef.current.modelDirectories.filter(
          (p) => p !== path,
        ),
      });
      setLibrary(await api.scanModels());
    });
  const saveProfile = (profile: ModelProfile) =>
    void action(
      "settings",
      async () => {
        const current = settingsRef.current;
        const next = current.modelProfiles.some((p) => p.id === profile.id)
          ? current.modelProfiles.map((p) =>
              p.id === profile.id ? profile : p,
            )
          : [...current.modelProfiles, profile];
        await persist({ ...current, modelProfiles: next });
        setEditingProfile(null);
      },
      "API profile saved.",
    );
  const deleteProfile = (id: string) =>
    void action(
      "settings",
      async () => {
        await persist({
          ...settingsRef.current,
          modelProfiles: settingsRef.current.modelProfiles.filter(
            (p) => p.id !== id,
          ),
        });
        setEditingProfile(null);
      },
      "API profile deleted.",
    );
  const deleteModel = () => {
    if (!detail || modelDeletionBlocked) return;
    const model = detail;
    void action(
      "delete-model",
      async () => {
        const result = await api.deleteModel(model);
        adoptSettings(result.settings, false);
        setLibrary(result.models);
        setDetail(null);
        setConfirmModelDelete(false);
        for (const warning of result.warnings) notify(warning, true);
      },
      "Model deleted.",
    );
  };
  const checkAccess = (transport: "https" | "lan") =>
    void action(
      transport === "https" ? "healthHttps" : "healthLan",
      async () => {
        const key = transport === "https" ? "remoteAccess" : "lanAccess";
        const signature = JSON.stringify(settingsRef.current[key]);
        const epoch = healthEpoch.current;
        const result = await api.checkRemoteAccess(transport);
        if (
          epoch === healthEpoch.current &&
          !pending.current.has("runner") &&
          signature === JSON.stringify(settingsRef.current[key])
        )
          setAccessHealth((current) => ({ ...current, [transport]: result }));
      },
    );
  useEffect(() => {
    if (!running) {
      automaticHealthSignatures.current = {};
      return;
    }
    if (!native || page !== "settings" || busy.runner) return;
    const endpoints = [
      {
        transport: "https" as const,
        enabled:
          settings.remoteAccess.enabled && settingsDraft.remoteAccess.enabled,
        live: remoteStatus?.running,
        config: settings.remoteAccess,
      },
      {
        transport: "lan" as const,
        enabled: settings.lanAccess.enabled && settingsDraft.lanAccess.enabled,
        live: lanStatus?.running,
        config: settings.lanAccess,
      },
    ];
    for (const endpoint of endpoints) {
      if (!endpoint.enabled || !endpoint.live) continue;
      if (
        pending.current.has(
          endpoint.transport === "https" ? "healthHttps" : "healthLan",
        )
      )
        continue;
      const signature = JSON.stringify(endpoint.config);
      if (automaticHealthSignatures.current[endpoint.transport] === signature)
        continue;
      automaticHealthSignatures.current[endpoint.transport] = signature;
      checkAccess(endpoint.transport);
    }
  }, [
    native,
    page,
    running,
    settings.remoteAccess,
    settings.lanAccess,
    settingsDraft.remoteAccess.enabled,
    settingsDraft.lanAccess.enabled,
    remoteStatus?.running,
    lanStatus?.running,
    busy.healthHttps,
    busy.healthLan,
    busy.runner,
  ]);
  const updateRemote = <K extends keyof Settings["remoteAccess"]>(
    key: K,
    value: Settings["remoteAccess"][K],
  ) =>
    setSettingsDraft((s) => ({
      ...s,
      remoteAccess: { ...s.remoteAccess, [key]: value },
    }));
  const profileForActive = profiles.find((p) => p.apiAlias === activeModel?.id);
  const context =
    activeModel?.contextSize ??
    profileForActive?.contextSize ??
    settings.contextSize;
  const runnerState = !native ? "Browser preview" : runner?.state || "Checking";
  const filtered = library.filter((m) =>
    (m.name + " " + m.path).toLowerCase().includes(filter.toLowerCase()),
  );
  return (
    <div className="app">
      <aside className="sidebar">
        <a
          href="#"
          className="brand"
          aria-label="Llama Deck overview"
          onClick={(e) => {
            e.preventDefault();
            navigate("overview");
          }}
        >
          <img className="brand-image" src={appIcon} alt="" />
          <span>Llama Deck</span>
        </a>
        <div className="workspace">
          <div className="workspace-avatar">
            <Icon name="harddrive" />
          </div>
          <div className="workspace-copy">
            <div className="workspace-name">This computer</div>
            <div className="workspace-meta">
              {snapshot?.system.hostname || "Local runtime"}
            </div>
          </div>
        </div>
        <div className="nav-label">Navigation</div>
        <nav className="nav-list" aria-label="Main navigation">
          {NAV.map((item) => (
            <button
              key={item.id}
              className={`nav-item ${page === item.id ? "active" : ""}`}
              onClick={() => navigate(item.id)}
              aria-label={item.label}
              aria-current={page === item.id ? "page" : undefined}
            >
              <Icon name={item.icon} />
              <span>{item.label}</span>
              {item.id === "library" && library.length > 0 && (
                <b className="nav-count">{library.length}</b>
              )}
              {item.id === "sessions" && processing.length > 0 && (
                <b className="nav-count">{processing.length}</b>
              )}
            </button>
          ))}
        </nav>
        <div className="sidebar-bottom">
          <button
            className={`nav-item ${page === "settings" ? "active" : ""}`}
            onClick={() => navigate("settings")}
            aria-label="Settings"
          >
            <Icon name="settings" />
            <span>Settings</span>
          </button>
          <div className="version-line">
            <span>Llama Deck</span>
            <span>v{version}</span>
          </div>
        </div>
      </aside>
      <main className="main">
        <div className="topbar">
          <div className="breadcrumb">
            <span>This computer</span>
            <Icon name="chevron" style={{ width: 11, height: 11 }} />
            <strong>
              {page === "settings"
                ? "Settings"
                : NAV.find((n) => n.id === page)?.label}
            </strong>
          </div>
          <div className="topbar-right">
            <RunnerControls
              runner={runner}
              service={serviceStatus}
              native={native}
              busy={!!busy.runner}
              operation={runnerOperation}
              blockedReason={
                busy.service
                  ? "The boot startup setting is changing."
                  : busy.settings
                    ? "Wait for the settings operation to finish."
                    : !settingsReady
                      ? "Settings are loading."
                      : undefined
              }
              onToggle={runnerAction}
              onRefresh={() => {
                void refresh();
                void refreshServices();
              }}
            />
            <button
              className="icon-button"
              onClick={() => navigate("settings")}
              aria-label="Open settings"
            >
              <Icon name="settings" />
            </button>
          </div>
        </div>
        <div className="content">
          {!native && (
            <Notice>
              Browser preview. Runtime controls, local files and telemetry
              require the desktop app.
            </Notice>
          )}
          {error && (
            <Notice tone="warning" icon="alert">
              {error}
            </Notice>
          )}
          {page === "overview" && (
            <>
              <PageHeading
                title="Overview"
                description="Runner status, model activity and system utilization."
              />
              <div className="grid stats">
                <StatCard
                  label="Generation rate"
                  value={number(snapshot?.metrics.generationTokensPerSecond, 1)}
                  unit="tok/s"
                  icon="bolt"
                  foot="Average reported by llama.cpp"
                />
                <StatCard
                  label="GPU memory"
                  value={
                    gpu?.memoryUsedBytes != null
                      ? number(gpu.memoryUsedBytes / 1e9, 1)
                      : "—"
                  }
                  unit={
                    gpu?.memoryTotalBytes
                      ? `/ ${number(gpu.memoryTotalBytes / 1e9)} GB`
                      : "GB"
                  }
                  icon="gpu"
                  foot={gpu?.name || "GPU telemetry unavailable"}
                  progress={
                    gpu?.memoryUsedBytes != null && gpu.memoryTotalBytes
                      ? (100 * gpu.memoryUsedBytes) / gpu.memoryTotalBytes
                      : null
                  }
                />
                <StatCard
                  label="CPU utilization"
                  value={snapshot ? number(snapshot.system.cpuPercent, 1) : "—"}
                  unit="%"
                  icon="cpu"
                  foot={
                    snapshot?.system.cpuName || "Host telemetry unavailable"
                  }
                  progress={snapshot?.system.cpuPercent}
                />
                <StatCard
                  label="Active slots"
                  value={snapshot ? number(processing.length) : "—"}
                  unit={snapshot ? `/ ${snapshot.slots.length}` : ""}
                  icon="activity"
                  foot="Inference requests across clients"
                />
              </div>
              <div className="dashboard-grid">
                <div>
                  <Panel
                    title="Runner"
                    icon="layers"
                    className="runner-panel"
                    action={
                      <Badge
                        tone={
                          runner?.state === "error"
                            ? "warning"
                            : runnerReady
                              ? "success"
                              : "neutral"
                        }
                      >
                        <span className={`dot ${runnerReady ? "" : "gray"}`} />
                        {runnerState}
                      </Badge>
                    }
                  >
                    <div className="panel-body">
                      {runner?.error && (
                        <Notice tone="warning">{runner.error}</Notice>
                      )}
                      <div className="runner-summary">
                        <div className="runner-model-icon">
                          <Icon name="layers" />
                        </div>
                        <div className="runner-model-copy">
                          <h3>{activeModel?.name || "No model loaded"}</h3>
                          <p>
                            {activeModel?.id ||
                              "Models load when a client requests an exposed API alias."}
                          </p>
                        </div>
                        {activeModel && <Badge tone="success">Loaded</Badge>}
                      </div>
                      <dl className="info-grid">
                        <div>
                          <dt>Runtime</dt>
                          <dd>{runner?.version || "llama.cpp"}</dd>
                        </div>
                        <div>
                          <dt>
                            {activeModel
                              ? "Allocated context"
                              : "Default context"}
                          </dt>
                          <dd>{number(context)} tokens</dd>
                        </div>
                        <div>
                          <dt>Local API</dt>
                          <dd>127.0.0.1:{settings.apiPort}</dd>
                        </div>
                      </dl>
                      <div className="runner-footer">
                        <span
                          className={`status-inline ${
                            runnerReady ? "success" : ""
                          }`}
                        >
                          <span
                            className={`dot ${runnerReady ? "" : "gray"}`}
                          />
                          {runnerReady
                            ? `Listening${
                                runner?.pid ? ` · PID ${runner.pid}` : ""
                              }`
                            : running
                              ? runnerState
                              : "Stopped"}
                        </span>
                        <Button
                          small
                          icon="folder"
                          onClick={() => navigate("library")}
                        >
                          API profiles
                        </Button>
                      </div>
                    </div>
                  </Panel>
                  <Panel title="Recent activity" icon="activity">
                    {snapshot?.logs.length ? (
                      <ul className="activity-list">
                        {snapshot.logs
                          .slice(-5)
                          .reverse()
                          .map((log, i) => (
                            <li
                              className="activity-row"
                              key={`${log.timestamp}-${i}`}
                            >
                              <div className="activity-symbol">
                                <Icon
                                  name={
                                    log.level === "error" ? "alert" : "terminal"
                                  }
                                />
                              </div>
                              <div className="activity-copy">
                                <strong>{log.message}</strong>
                                <p>{log.level}</p>
                              </div>
                              <span className="activity-time">
                                {relativeTime(log.timestamp)}
                              </span>
                            </li>
                          ))}
                      </ul>
                    ) : (
                      <Empty icon="activity" title="No runtime events">
                        Runner events appear here.
                      </Empty>
                    )}
                  </Panel>
                </div>
                <div className="stack">
                  <Panel
                    title="System resources"
                    icon="gpu"
                    action={
                      <Badge tone="neutral">
                        {snapshot?.system.os || "This computer"}
                      </Badge>
                    }
                  >
                    <div className="panel-body">
                      <div className="utilization-section">
                        <Meter
                          label="GPU utilization"
                          value={gpu?.usagePercent}
                          right={percentage(gpu?.usagePercent)}
                        />
                        <Meter
                          label="System memory"
                          value={
                            snapshot?.system.memoryTotalBytes
                              ? (100 * snapshot.system.memoryUsedBytes) /
                                snapshot.system.memoryTotalBytes
                              : null
                          }
                          right={
                            snapshot
                              ? `${bytes(
                                  snapshot.system.memoryUsedBytes,
                                )} / ${bytes(snapshot.system.memoryTotalBytes)}`
                              : "—"
                          }
                        />
                      </div>
                      <div className="metric-grid">
                        <div>
                          <span>GPU temperature</span>
                          <strong>
                            {gpu?.temperatureC != null
                              ? `${number(gpu.temperatureC)} °C`
                              : "—"}
                          </strong>
                        </div>
                        <div>
                          <span>Power draw</span>
                          <strong>
                            {gpu?.powerWatts != null
                              ? `${number(gpu.powerWatts)} W`
                              : "—"}
                          </strong>
                        </div>
                        <div>
                          <span>API latency</span>
                          <strong>
                            {runner?.latencyMs != null
                              ? `${number(runner.latencyMs)} ms`
                              : "—"}
                          </strong>
                        </div>
                        <div>
                          <span>Prompt processing</span>
                          <strong>
                            {snapshot?.metrics.promptTokensPerSecond != null
                              ? `${number(
                                  snapshot.metrics.promptTokensPerSecond,
                                )} tok/s`
                              : "—"}
                          </strong>
                        </div>
                      </div>
                    </div>
                  </Panel>
                  <Panel title="API catalog" icon="folder">
                    <div className="panel-body">
                      <div className="catalog-summary">
                        <strong>{enabledProfiles.length}</strong>
                        <span>
                          enabled profiles · {library.length} GGUF files
                        </span>
                      </div>
                      <p className="status-description">
                        Clients select an exposed alias. Each profile can have a
                        separate context allocation and a matching draft model.
                      </p>
                      <div className="inline-actions" style={{ marginTop: 18 }}>
                        <Button small onClick={() => navigate("library")}>
                          Manage profiles
                        </Button>
                        <Button small onClick={() => navigate("connections")}>
                          Client configuration
                        </Button>
                      </div>
                    </div>
                  </Panel>
                </div>
              </div>
              <footer className="footer-note">
                <span>
                  {snapshot
                    ? `Updated ${new Date(
                        snapshot.timestamp,
                      ).toLocaleTimeString()}`
                    : "No native telemetry in browser preview"}
                </span>
                <span>{enabledProfiles.length} API profiles exposed</span>
              </footer>
            </>
          )}
          {page === "library" && (
            <>
              <PageHeading
                title="Model library"
                description="Scanned GGUF files and the API profiles exposed to clients."
              >
                <Button
                  icon="refresh"
                  busy={!!busy.scan}
                  disabled={!native}
                  disabledReason={nativeReason}
                  onClick={() =>
                    void action("scan", async () =>
                      setLibrary(await api.scanModels()),
                    )
                  }
                >
                  Scan folders
                </Button>
              </PageHeading>
              <LockedSection {...lockProps}>
                <Panel
                  title="Model folders"
                  icon="folder"
                  action={
                    <Button
                      small
                      icon="plus"
                      disabled={!native || !!configReason}
                      disabledReason={!native ? nativeReason : configReason}
                      busy={!!busy.settings}
                      onClick={addFolders}
                    >
                      Add folder
                    </Button>
                  }
                >
                  <div className="panel-body">
                    <div className="folders" style={{ marginBottom: 0 }}>
                      {settings.modelDirectories.length ? (
                        settings.modelDirectories.map((path) => (
                          <div className="folder-chip" key={path}>
                            <Icon name="folder" />
                            <Tooltip
                              content={path}
                              focusable
                              className="folder-path-hint"
                            >
                              <span>{path}</span>
                            </Tooltip>
                            <ControlHint
                              reason={
                                configReason ||
                                "Remove this folder from scanning"
                              }
                            >
                              <button
                                disabled={!native || !!configReason}
                                onClick={() => removeFolder(path)}
                                aria-label={`Remove ${path} from scanning`}
                              >
                                <Icon name="close" />
                              </button>
                            </ControlHint>
                          </div>
                        ))
                      ) : (
                        <span className="form-help">
                          Add a model folder, including an LM Studio download
                          folder if needed. Files are read in place.
                        </span>
                      )}
                    </div>
                  </div>
                </Panel>
              </LockedSection>
              <div className="toolbar" style={{ marginTop: 23 }}>
                <div className="search-field">
                  <Icon name="search" />
                  <input
                    aria-label="Filter local models"
                    value={filter}
                    onChange={(e) => setFilter(e.target.value)}
                    placeholder="Filter models or paths…"
                  />
                </div>
                <span className="tiny muted">
                  {enabledProfiles.length} enabled profiles ·{" "}
                  {bytes(library.reduce((sum, m) => sum + m.sizeBytes, 0))} on
                  disk
                </span>
              </div>
              <LockedSection {...lockProps}>
                <Panel
                  title="Models"
                  icon="harddrive"
                  subtitle="GGUF files on disk. Create an API profile to make a model available to clients."
                >
                  {library.length ? (
                    <div className="table-wrap">
                      <table className="model-table">
                        <thead>
                          <tr>
                            <th>Model file</th>
                            <th>Quantization</th>
                            <th>Size</th>
                            <th>Profiles</th>
                            <th className="model-actions-heading">Actions</th>
                          </tr>
                        </thead>
                        <tbody>
                          {filtered.map((model) => {
                            const matching = profiles.filter(
                              (profile) => profile.modelPath === model.path,
                            );
                            return (
                              <tr key={model.id}>
                                <td>
                                  <div className="table-name">
                                    <div className="model-tile-icon">
                                      <Icon
                                        name={
                                          model.isAuxiliary ? "plug" : "layers"
                                        }
                                      />
                                    </div>
                                    <div>
                                      <div className="model-title">
                                        {model.name}
                                      </div>
                                      <Tooltip
                                        content={model.path}
                                        focusable
                                        className="model-path-hint"
                                      >
                                        <span className="model-path">
                                          {model.path}
                                        </span>
                                      </Tooltip>
                                      {model.error && (
                                        <p className="model-error">
                                          {model.error}
                                        </p>
                                      )}
                                    </div>
                                  </div>
                                </td>
                                <td>
                                  <Badge tone="neutral">
                                    {model.quantization || "GGUF"}
                                  </Badge>
                                </td>
                                <td>{bytes(model.sizeBytes)}</td>
                                <td>
                                  {model.isAuxiliary ? (
                                    <Badge tone="neutral">
                                      Draft / auxiliary
                                    </Badge>
                                  ) : (
                                    <span className="muted">
                                      {matching.length || "None"}
                                    </span>
                                  )}
                                </td>
                                <td>
                                  <div className="model-row-actions raw-model-actions">
                                    {!model.isAuxiliary && (
                                      <Button
                                        small
                                        icon="plus"
                                        ariaLabel={`Create API profile for ${model.name}`}
                                        title="Create API profile"
                                        disabled={
                                          !native ||
                                          !!configReason ||
                                          !!model.error
                                        }
                                        disabledReason={
                                          !native
                                            ? nativeReason
                                            : model.error || configReason
                                        }
                                        onClick={() => createProfile(model)}
                                      />
                                    )}
                                    <button
                                      className="icon-button model-details-button"
                                      onClick={() => setDetail(model)}
                                      aria-label={`Details for ${model.name}`}
                                    >
                                      <Icon name="chevron" />
                                    </button>
                                  </div>
                                </td>
                              </tr>
                            );
                          })}
                          {!filtered.length && (
                            <tr>
                              <td colSpan={5}>
                                <Empty
                                  icon="search"
                                  title="No matching files"
                                />
                              </td>
                            </tr>
                          )}
                        </tbody>
                      </table>
                    </div>
                  ) : (
                    <Empty
                      icon="folder"
                      title="No GGUF files found"
                      action={
                        <Button
                          icon="plus"
                          disabled={!native || !!configReason}
                          disabledReason={!native ? nativeReason : configReason}
                          onClick={addFolders}
                        >
                          Add a folder
                        </Button>
                      }
                    >
                      Choose a folder containing model files, then scan it.
                    </Empty>
                  )}
                </Panel>
              </LockedSection>
              <div className="library-profiles-section">
                <LockedSection {...lockProps}>
                  <Panel
                    title="API profiles"
                    icon="layers"
                    subtitle="Only enabled profiles are exposed to your harness. Each alias has its own context and generation settings."
                    action={
                      <Button
                        small
                        icon="plus"
                        disabled={
                          !native || !!configReason || !availableModels.length
                        }
                        disabledReason={
                          !native
                            ? nativeReason
                            : configReason ||
                              "Scan a complete target model first."
                        }
                        onClick={openProfilePicker}
                      >
                        Create profile
                      </Button>
                    }
                  >
                    {profiles.length ? (
                      <div className="table-wrap">
                        <table className="model-table">
                          <thead>
                            <tr>
                              <th>API alias</th>
                              <th>Context</th>
                              <th>Draft</th>
                              <th>Exposed</th>
                              <th />
                            </tr>
                          </thead>
                          <tbody>
                            {profiles.map((profile) => (
                              <tr key={profile.id}>
                                <td>
                                  <strong className="model-title">
                                    {profile.apiAlias}
                                  </strong>
                                  <div className="model-path">
                                    {profile.name}
                                  </div>
                                </td>
                                <td>
                                  {number(
                                    profile.contextSize ?? settings.contextSize,
                                  )}
                                </td>
                                <td>
                                  {profile.draft
                                    ? `${
                                        profile.draft.specType ===
                                        "draft-dflash"
                                          ? "DFlash"
                                          : "Draft"
                                      } · ${profile.draft.draftMax}`
                                    : "None"}
                                </td>
                                <td>
                                  <Switch
                                    checked={profile.enabled}
                                    label={`Expose ${profile.apiAlias}`}
                                    disabled={!native || !!configReason}
                                    disabledReason={
                                      !native ? nativeReason : configReason
                                    }
                                    onChange={() =>
                                      saveProfile({
                                        ...profile,
                                        enabled: !profile.enabled,
                                      })
                                    }
                                  />
                                </td>
                                <td>
                                  <div className="model-row-actions">
                                    <Button
                                      small
                                      icon="settings"
                                      disabled={!native || !!configReason}
                                      disabledReason={
                                        !native ? nativeReason : configReason
                                      }
                                      onClick={() => setEditingProfile(profile)}
                                    >
                                      Edit
                                    </Button>
                                    <Button
                                      small
                                      icon="plus"
                                      disabled={!native || !!configReason}
                                      disabledReason={
                                        !native ? nativeReason : configReason
                                      }
                                      onClick={() =>
                                        setEditingProfile({
                                          ...structuredClone(profile),
                                          id: crypto.randomUUID(),
                                          apiAlias: profile.apiAlias + "-copy",
                                          name: profile.name + " (copy)",
                                        })
                                      }
                                    >
                                      Duplicate
                                    </Button>
                                  </div>
                                </td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    ) : (
                      <Empty icon="layers" title="No API profiles">
                        Create a profile from a target model. Clients request
                        its alias; the runner loads its model and optional draft
                        automatically.
                      </Empty>
                    )}
                  </Panel>
                </LockedSection>
              </div>
            </>
          )}
          {page === "discover" && (
            <Discover
              native={native}
              settings={settings}
              system={snapshot?.system || null}
              downloads={snapshot?.downloads || []}
              downloadsReady={
                snapshot ? snapshot.downloadQueueReady ?? true : !native
              }
              downloadError={snapshot?.downloadQueueError || null}
              onNotify={notify}
              onRefresh={refresh}
            />
          )}
          {page === "sessions" && (
            <Sessions
              snapshot={snapshot}
              settings={settings}
              native={native}
              notify={notify}
              onRefresh={refresh}
            />
          )}
          {page === "connections" && (
            <Connections
              library={library}
              settings={settings}
              remoteStatus={remoteStatus}
              lanStatus={lanStatus}
              hostname={snapshot?.system.hostname}
              onCopy={(text) => void copy(text)}
              onOpenSettings={() => navigate("settings")}
              onOpenLibrary={() => navigate("library")}
            />
          )}
          {page === "settings" && (
            <>
              <PageHeading
                title="Settings"
                description="Desktop behavior, inference defaults and network access."
              />
              {settingsDirty && (
                <div className="settings-save-bar" role="status">
                  <div>
                    <strong>Unsaved changes</strong>
                    <p>Save to apply these settings.</p>
                  </div>
                  <div className="settings-save-actions">
                    <Button
                      small
                      variant="ghost"
                      disabled={!!busy.settings || !!busy.service}
                      disabledReason="Wait for the current settings operation to finish."
                      onClick={() => {
                        setSettingsDraft(structuredClone(settingsRef.current));
                        setSettingsSaveError(null);
                      }}
                    >
                      Cancel
                    </Button>
                    <Button
                      variant="primary"
                      icon="check"
                      busy={!!busy.settings}
                      disabled={!native || !settingsReady || !!busy.service}
                      disabledReason={
                        !native
                          ? nativeReason
                          : busy.service
                            ? "Wait for the boot startup update to finish."
                            : "Settings are loading."
                      }
                      onClick={() => void saveSettings()}
                    >
                      Save changes
                    </Button>
                  </div>
                </div>
              )}
              {settingsSaveError && !pendingNavigation && (
                <div className="settings-save-error">
                  <Notice tone="warning">{settingsSaveError}</Notice>
                </div>
              )}
              <div className="settings-layout">
                <Panel title="Desktop startup" icon="sun">
                  <Setting
                    title="Runner before login"
                    description="Install a system service to start the runner before desktop login. Turning this off removes the service and returns to the app-managed runner. Applies immediately and requires system approval. Encrypted disks still need their boot passphrase."
                  >
                    <Switch
                      label="Runner before login"
                      checked={settings.runnerBeforeLogin}
                      disabled={!!bootStartupReason}
                      disabledReason={bootStartupReason}
                      onChange={() => {
                        const enabled = !settingsRef.current.runnerBeforeLogin;
                        void action(
                          "service",
                          async () => {
                            let failed = false;
                            let failure: unknown;
                            let result: SystemServiceStatus | undefined;
                            try {
                              result = await api.installSystemService(enabled);
                              if (result) setServiceStatus(result);
                            } catch (error) {
                              failed = true;
                              failure = error;
                            }
                            try {
                              const updated = await api.getSettings();
                              adoptSettings(
                                updated,
                                false,
                                undefined,
                                updated.runnerBeforeLogin,
                              );
                            } catch (error) {
                              if (!failed) throw error;
                            } finally {
                              await refreshServices();
                            }
                            if (failed) throw failure;
                            if (result?.warning) notify(result.warning, true);
                            else notify(enabled ? "Boot startup enabled." : "Boot startup disabled.");
                          },
                        );
                      }}
                    />
                  </Setting>
                  {settings.runnerBeforeLogin && (
                    <p className="startup-managed-note">
                      Runner before login keeps the desktop startup options
                      below enabled. Turn it off to edit them.
                    </p>
                  )}
                  <Setting
                    title="Open the app at login"
                    description="Open the desktop app when you sign in."
                  >
                    <Switch
                      label="Open the app at login"
                      checked={
                        settings.runnerBeforeLogin || settingsDraft.appAutostart
                      }
                      onChange={() =>
                        setSettingsDraft((value) => ({
                          ...value,
                          appAutostart: !value.appAutostart,
                        }))
                      }
                      disabled={
                        !native ||
                        settings.runnerBeforeLogin ||
                        !!loginStartupReason ||
                        !!busy.settings ||
                        !!busy.service
                      }
                      disabledReason={
                        !native
                          ? nativeReason
                          : settings.runnerBeforeLogin
                            ? "Managed by Runner before login."
                            : loginStartupReason ||
                              "A startup setting is being applied."
                      }
                    />
                  </Setting>
                  <div
                    className={
                      !settings.runnerBeforeLogin && !settingsDraft.appAutostart
                        ? "dependent-setting is-disabled"
                        : "dependent-setting"
                    }
                  >
                    <Setting
                      title="Start in the system tray"
                      description="Hide the window at desktop login. A manual launch opens it."
                    >
                      <Switch
                        label="Start in the system tray"
                        checked={
                          settings.runnerBeforeLogin ||
                          (settingsDraft.appAutostart &&
                            settingsDraft.startMinimized)
                        }
                        onChange={() =>
                          setSettingsDraft((value) => ({
                            ...value,
                            startMinimized: !value.startMinimized,
                          }))
                        }
                        disabled={
                          !native ||
                          settings.runnerBeforeLogin ||
                          !settingsDraft.appAutostart ||
                          !!busy.settings ||
                          !!busy.service
                        }
                        disabledReason={
                          !native
                            ? nativeReason
                            : settings.runnerBeforeLogin
                              ? "Managed by Runner before login."
                              : !settingsDraft.appAutostart
                                ? "Enable Open the app at login first."
                                : "A startup setting is being applied."
                        }
                      />
                    </Setting>
                  </div>
                  <Setting
                    title="Start runner with app"
                    description="Start the same runner when the desktop app opens. Reuse it if it is already running."
                  >
                    <Switch
                      label="Start runner with app"
                      checked={
                        settings.runnerBeforeLogin ||
                        settingsDraft.runnerAutostart
                      }
                      onChange={() =>
                        setSettingsDraft((value) => ({
                          ...value,
                          runnerAutostart: !value.runnerAutostart,
                        }))
                      }
                      disabled={
                        !native ||
                        settings.runnerBeforeLogin ||
                        !!busy.settings ||
                        !!busy.service
                      }
                      disabledReason={
                        !native
                          ? nativeReason
                          : settings.runnerBeforeLogin
                            ? "Managed by Runner before login."
                            : "A startup setting is being applied."
                      }
                    />
                  </Setting>
                  <Setting
                    title="Keep running when the window closes"
                    description="Close the window to the tray while inference keeps running. Quit in the tray menu stops the runner and exits the app."
                  >
                    <Switch
                      label="Keep running when the window closes"
                      checked={
                        settings.runnerBeforeLogin || settingsDraft.closeToTray
                      }
                      onChange={() =>
                        setSettingsDraft((value) => ({
                          ...value,
                          closeToTray: !value.closeToTray,
                        }))
                      }
                      disabled={
                        !native ||
                        settings.runnerBeforeLogin ||
                        !!busy.settings ||
                        !!busy.service
                      }
                      disabledReason={
                        !native
                          ? nativeReason
                          : settings.runnerBeforeLogin
                            ? "Managed by Runner before login."
                            : "A startup setting is being applied."
                      }
                    />
                  </Setting>
                  {(serviceStatusError || serviceStatus?.warning) && (
                    <div className="startup-status-note">
                      <Notice tone="warning">
                        {serviceStatusError || serviceStatus?.warning}
                        <Button
                          small
                          icon="refresh"
                          busy={serviceStatusChecking}
                          onClick={() => void refreshServices()}
                        >
                          Check service status
                        </Button>
                      </Notice>
                    </div>
                  )}
                </Panel>
                <LockedSection {...lockProps}>
                  <Panel title="Inference defaults" icon="cpu">
                    <div className="panel-body">
                      <div className="two-col-fields">
                        <Field
                          label="Local API port"
                          help="Loopback administrative and inference endpoint."
                        >
                          <input
                            id="local-api-port"
                            className="text-input"
                            type="number"
                            min={1024}
                            max={65535}
                            value={settingsDraft.apiPort}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                apiPort: Number(e.target.value),
                              }))
                            }
                          />
                        </Field>
                        <Field
                          label="Default context"
                          help="Profiles can override this allocation."
                        >
                          <Select
                            id="default-context"
                            value={settingsDraft.contextSize}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                contextSize: Number(e.target.value),
                              }))
                            }
                          >
                            {CONTEXT_PRESETS.map((n) => (
                              <option key={n} value={n}>
                                {n.toLocaleString()} tokens
                              </option>
                            ))}
                          </Select>
                        </Field>
                        <Field
                          label="Unload idle models"
                          help="Release model weights and KV cache only after all inference work finishes, including reasoning. The next request reloads the model; the runner stays available."
                        >
                          <Select
                            id="model-idle-timeout"
                            value={settingsDraft.modelIdleTimeoutSeconds}
                            onChange={(event) =>
                              setSettingsDraft((value) => ({
                                ...value,
                                modelIdleTimeoutSeconds: Number(
                                  event.target.value,
                                ),
                              }))
                            }
                          >
                            <option value={0}>Never</option>
                            <option value={30}>After 30 seconds</option>
                            <option value={60}>After 1 minute</option>
                            <option value={120}>After 2 minutes</option>
                            <option value={300}>After 5 minutes</option>
                            <option value={600}>After 10 minutes</option>
                            <option value={1800}>After 30 minutes</option>
                            <option value={3600}>After 1 hour</option>
                          </Select>
                        </Field>
                        <Field
                          label="GPU layers"
                          help="Use all, auto or a non-negative layer count."
                        >
                          <input
                            id="gpu-layers"
                            className="text-input"
                            value={settingsDraft.gpuLayers}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                gpuLayers: e.target.value,
                              }))
                            }
                          />
                        </Field>
                        <Field
                          label="Default device"
                          help="Empty uses the runtime’s automatic selection."
                        >
                          <input
                            id="default-device"
                            className="text-input"
                            value={settingsDraft.device}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                device: e.target.value,
                              }))
                            }
                            placeholder="Automatic"
                          />
                        </Field>
                      </div>
                    </div>
                    <Setting
                      title="AMD Vulkan memory workaround"
                      description="Disable host-visible VRAM allocation for Radeon systems affected by a small PCIe BAR aperture."
                    >
                      <Switch
                        label="AMD Vulkan memory workaround"
                        checked={settingsDraft.amdVulkanWorkaround}
                        onChange={() =>
                          setSettingsDraft((s) => ({
                            ...s,
                            amdVulkanWorkaround: !s.amdVulkanWorkaround,
                          }))
                        }
                        disabled={!native || !!busy.settings}
                        disabledReason={
                          !native ? nativeReason : "Settings are being saved."
                        }
                      />
                    </Setting>
                  </Panel>
                </LockedSection>
                <Panel title="Model downloads" icon="download">
                  <div className="panel-body">
                    <Field
                      label="Download folder"
                      help="Verified model files are saved here."
                    >
                      <div className="form-row">
                        <input
                          id="download-folder"
                          className="text-input"
                          value={settingsDraft.downloadDirectory}
                          onChange={(e) =>
                            setSettingsDraft((s) => ({
                              ...s,
                              downloadDirectory: e.target.value,
                            }))
                          }
                        />
                        <Button
                          icon="folder"
                          busy={!!busy.directory}
                          disabled={!native}
                          disabledReason={nativeReason}
                          onClick={() =>
                            void action("directory", async () => {
                              const paths = await api.chooseDirectories();
                              if (paths[0])
                                setSettingsDraft((s) => ({
                                  ...s,
                                  downloadDirectory: paths[0],
                                }));
                            })
                          }
                        >
                          Browse
                        </Button>
                      </div>
                    </Field>
                  </div>
                </Panel>
                <div id="lan-access">
                  <LockedSection
                    locked={transitioning || !!busy.service}
                    title="Runner state is changing"
                    reason="Wait for the runner or boot startup update to finish."
                  >
                    <Panel
                      title="LAN access"
                      icon="plug"
                      action={
                        <Badge
                          tone={lanStatus?.running ? "success" : "neutral"}
                        >
                          {lanStatus?.running ? "Running" : "Stopped"}
                        </Badge>
                      }
                    >
                      <Setting
                        title="Enable LAN inference"
                        description="Allow clients on your trusted local network to connect over HTTP with a Bearer API key."
                      >
                        <Switch
                          label="Enable LAN inference"
                          checked={settingsDraft.lanAccess.enabled}
                          disabled={!native || !!busy.settings}
                          disabledReason={
                            !native ? nativeReason : "Settings are being saved."
                          }
                          onChange={() =>
                            setSettingsDraft((value) => ({
                              ...value,
                              lanAccess: {
                                ...value.lanAccess,
                                enabled: !value.lanAccess.enabled,
                              },
                            }))
                          }
                        />
                      </Setting>
                      <LockedSection
                        locked={!settingsDraft.lanAccess.enabled}
                        title="LAN access is off"
                        reason="Enable LAN inference to configure its endpoint."
                      >
                        <div className="panel-body network-settings-body">
                          <Notice tone="warning">
                            HTTP sends requests and the API key without
                            encryption. Use this only on a trusted LAN; use
                            HTTPS or an SSH tunnel across untrusted networks.
                          </Notice>
                          <div className="two-col-fields">
                            <Field
                              label="LAN hostname"
                              help="Optional LAN IP or hostname advertised to clients. Empty uses a detected local address."
                            >
                              <input
                                id="lan-hostname"
                                className="text-input"
                                placeholder="192.168.1.42"
                                value={settingsDraft.lanAccess.advertisedHost}
                                onChange={(event) =>
                                  setSettingsDraft((value) => ({
                                    ...value,
                                    lanAccess: {
                                      ...value.lanAccess,
                                      advertisedHost: event.target.value,
                                    },
                                  }))
                                }
                              />
                            </Field>
                            <Field label="LAN port">
                              <input
                                id="lan-port"
                                type="number"
                                min={1024}
                                max={65535}
                                className="text-input"
                                value={settingsDraft.lanAccess.port}
                                onChange={(event) =>
                                  setSettingsDraft((value) => ({
                                    ...value,
                                    lanAccess: {
                                      ...value.lanAccess,
                                      port: Number(event.target.value),
                                    },
                                  }))
                                }
                              />
                            </Field>
                            <Field
                              label="LAN bind address"
                              help="0.0.0.0 listens on all IPv4 interfaces."
                            >
                              <input
                                id="lan-bind-address"
                                className="text-input"
                                value={settingsDraft.lanAccess.bindAddress}
                                onChange={(event) =>
                                  setSettingsDraft((value) => ({
                                    ...value,
                                    lanAccess: {
                                      ...value.lanAccess,
                                      bindAddress: event.target.value,
                                    },
                                  }))
                                }
                              />
                            </Field>
                          </div>
                          <p className="form-help">
                            LAN and HTTPS use the same API key. Only inference
                            endpoints are exposed; desktop administration stays
                            on loopback.
                          </p>
                          {lanStatus?.error && (
                            <Notice tone="warning">{lanStatus.error}</Notice>
                          )}
                        </div>
                      </LockedSection>
                    </Panel>
                  </LockedSection>
                </div>
                {settingsDraft.lanAccess.enabled &&
                  settings.lanAccess.enabled &&
                  running && (
                    <AccessHealthPanel
                      transport="lan"
                      health={accessHealth.lan}
                      endpoint={lanStatus?.url}
                      busy={!!busy.healthLan}
                      disabled={
                        JSON.stringify(settingsDraft.lanAccess) !==
                        JSON.stringify(settings.lanAccess)
                      }
                      onCheck={() => checkAccess("lan")}
                    />
                  )}
                <div id="remote-access">
                  <LockedSection
                    locked={transitioning || !!busy.service}
                    title="Runner state is changing"
                    reason="Wait for the runner or boot startup update to finish before changing network access."
                  >
                    <Panel
                      title="Remote HTTPS access"
                      icon="globe"
                      action={
                        <Badge
                          tone={remoteStatus?.running ? "success" : "neutral"}
                        >
                          {remoteStatus?.running ? "Running" : "Stopped"}
                        </Badge>
                      }
                    >
                      <Setting
                        title="Enable remote inference"
                        description="Serve inference over HTTPS with a Bearer API key. Administrative routes remain on loopback."
                      >
                        <Switch
                          label="Enable remote inference"
                          checked={settingsDraft.remoteAccess.enabled}
                          onChange={() =>
                            updateRemote(
                              "enabled",
                              !settingsDraft.remoteAccess.enabled,
                            )
                          }
                          disabled={!native || !!busy.settings}
                          disabledReason={
                            !native ? nativeReason : "Settings are being saved."
                          }
                        />
                      </Setting>
                      <LockedSection
                        locked={!settingsDraft.remoteAccess.enabled}
                        title="HTTPS access is off"
                        reason="Enable remote inference to configure HTTPS access."
                      >
                        <div className="panel-body network-settings-body">
                          <div className="two-col-fields">
                            <Field
                              label="Advertised hostname"
                              help="Reachable hostname or IP address, included in the TLS certificate."
                            >
                              <input
                                id="advertised-hostname"
                                className="text-input"
                                value={
                                  settingsDraft.remoteAccess.advertisedHost
                                }
                                placeholder="models.example.com or LAN IP"
                                onChange={(e) =>
                                  updateRemote("advertisedHost", e.target.value)
                                }
                              />
                            </Field>
                            <Field label="HTTPS port">
                              <input
                                id="https-port"
                                className="text-input"
                                type="number"
                                min={1024}
                                max={65535}
                                value={settingsDraft.remoteAccess.port}
                                onChange={(e) =>
                                  updateRemote("port", Number(e.target.value))
                                }
                              />
                            </Field>
                            <Field
                              label="Bind address"
                              help="0.0.0.0 listens on every IPv4 interface."
                            >
                              <input
                                id="bind-address"
                                className="text-input"
                                value={settingsDraft.remoteAccess.bindAddress}
                                onChange={(e) =>
                                  updateRemote("bindAddress", e.target.value)
                                }
                              />
                            </Field>
                          </div>
                          <details className="advanced-settings">
                            <summary>Custom TLS certificate</summary>
                            <div
                              className="two-col-fields"
                              style={{ marginTop: 16 }}
                            >
                              <Field
                                label="Certificate path"
                                help="Empty generates a managed CA and server certificate."
                              >
                                <input
                                  id="certificate-path"
                                  className="text-input"
                                  value={
                                    settingsDraft.remoteAccess.certificatePath
                                  }
                                  onChange={(e) =>
                                    updateRemote(
                                      "certificatePath",
                                      e.target.value,
                                    )
                                  }
                                />
                              </Field>
                              <Field
                                label="Private key path"
                                help="PEM file stored on this computer."
                              >
                                <input
                                  id="private-key-path"
                                  className="text-input"
                                  value={
                                    settingsDraft.remoteAccess.privateKeyPath
                                  }
                                  onChange={(e) =>
                                    updateRemote(
                                      "privateKeyPath",
                                      e.target.value,
                                    )
                                  }
                                />
                              </Field>
                            </div>
                          </details>
                          <p className="form-help">
                            Outside the LAN, use a reachable public address with
                            TCP port forwarding, or a VPN. Llama Deck does not
                            create a relay or change router configuration.
                          </p>
                          {settings.remoteAccess.enabled &&
                            !remoteStatus?.running &&
                            !running && (
                              <Notice>
                                HTTPS activates when the runner starts. Start
                                the runner to generate the managed certificate
                                and activate the saved endpoint.
                                <div style={{ marginTop: 10 }}>
                                  <Button
                                    icon="play"
                                    busy={!!busy.runner}
                                    disabled={
                                      !native ||
                                      transitioning ||
                                      !!busy.settings ||
                                      !!busy.service
                                    }
                                    disabledReason={
                                      !native
                                        ? nativeReason
                                        : "Wait for the current configuration operation to finish."
                                    }
                                    onClick={() =>
                                      void action(
                                        "runner",
                                        async () => {
                                          await api.startRunner();
                                          void refreshServices();
                                        },
                                        "Runner started.",
                                      )
                                    }
                                  >
                                    Start runner
                                  </Button>
                                </div>
                              </Notice>
                            )}
                          {remoteStatus?.error && (
                            <Notice tone="warning">{remoteStatus.error}</Notice>
                          )}
                        </div>
                      </LockedSection>
                    </Panel>
                  </LockedSection>
                </div>
                {settingsDraft.remoteAccess.enabled &&
                  settings.remoteAccess.enabled &&
                  running && (
                    <AccessHealthPanel
                      transport="https"
                      health={accessHealth.https}
                      endpoint={remoteStatus?.url}
                      busy={!!busy.healthHttps}
                      disabled={
                        JSON.stringify(settingsDraft.remoteAccess) !==
                        JSON.stringify(settings.remoteAccess)
                      }
                      onCheck={() => checkAccess("https")}
                    />
                  )}
                <LockedSection
                  locked={
                    !(
                      settingsDraft.remoteAccess.enabled ||
                      settingsDraft.lanAccess.enabled
                    ) || !(remoteStatus?.configured || lanStatus?.configured)
                  }
                  title="Remote credentials are unavailable"
                  reason="Enable LAN or HTTPS access, save your settings and start the runner to generate credentials."
                  action={
                    <Button
                      onClick={() =>
                        document
                          .getElementById("remote-access")
                          ?.scrollIntoView({
                            behavior: "smooth",
                            block: "center",
                          })
                      }
                    >
                      Open remote access settings
                    </Button>
                  }
                >
                  <Panel title="API credentials and TLS trust" icon="shield">
                    <div className="panel-body">
                      <p className="section-caption">
                        Reveal or copy the API key explicitly. Rotating it
                        invalidates the previous key immediately.
                      </p>
                      <div
                        className="inline-actions"
                        style={{ flexWrap: "wrap" }}
                      >
                        <Button
                          disabled={
                            !native ||
                            !(remoteStatus?.configured || lanStatus?.configured)
                          }
                          disabledReason={
                            !native
                              ? nativeReason
                              : "Save the remote access settings first."
                          }
                          busy={!!busy.key}
                          onClick={() =>
                            void action("key", async () =>
                              setRemoteKey(await api.revealRemoteKey()),
                            )
                          }
                        >
                          {remoteKey ? "Reveal again" : "Reveal API key"}
                        </Button>
                        <Button
                          icon="copy"
                          disabled={
                            !native ||
                            !(remoteStatus?.configured || lanStatus?.configured)
                          }
                          disabledReason={
                            !native
                              ? nativeReason
                              : "Save the remote access settings first."
                          }
                          busy={!!busy.keycopy}
                          onClick={() =>
                            void action("keycopy", async () =>
                              copy(await api.revealRemoteKey()),
                            )
                          }
                        >
                          Copy API key
                        </Button>
                        <Button
                          variant="danger"
                          disabled={
                            !native ||
                            !(remoteStatus?.configured || lanStatus?.configured)
                          }
                          disabledReason={
                            !native
                              ? nativeReason
                              : "Save the remote access settings first."
                          }
                          busy={!!busy.rotatekey}
                          onClick={() =>
                            void action(
                              "rotatekey",
                              async () => {
                                setRemoteKey(await api.rotateRemoteKey());
                                void refreshServices();
                              },
                              "API key rotated. Update connected clients.",
                            )
                          }
                        >
                          Rotate API key
                        </Button>
                        {remoteKey && (
                          <Button onClick={() => setRemoteKey(null)}>
                            Hide key
                          </Button>
                        )}
                      </div>
                      {remoteKey && (
                        <input
                          className="text-input revealed-key"
                          aria-label="Revealed API key"
                          readOnly
                          value={remoteKey}
                        />
                      )}
                      <LockedSection
                        locked={!settingsDraft.remoteAccess.enabled}
                        title="TLS trust is used by HTTPS"
                        reason="Enable HTTPS access to manage its certificate."
                      >
                        <div className="trust-details">
                          <Field label="Certificate fingerprint">
                            <div className="field-static">
                              {remoteStatus?.certificateFingerprint ||
                                "Not generated"}
                            </div>
                          </Field>
                          <Button
                            icon="copy"
                            disabled={!remoteStatus?.caCertificate}
                            disabledReason="A managed CA certificate has not been generated."
                            onClick={() =>
                              void copy(remoteStatus!.caCertificate!)
                            }
                          >
                            Copy CA certificate
                          </Button>
                        </div>
                      </LockedSection>
                      <p className="form-help">
                        LAN uses HTTP and needs no certificate. For HTTPS, trust
                        the exported CA on each client, or use a publicly
                        trusted custom certificate. Compare the fingerprint over
                        a trusted channel.
                      </p>
                    </div>
                  </Panel>
                </LockedSection>
                {native && serviceStatus?.installed && (
                  <Panel title="Danger zone" icon="alert" className="danger-zone">
                    <Setting
                      title="Uninstall runner service"
                      description={serviceStatus.warning || "Remove the system service, its startup entries and its permissions. The app-managed runner remains available. Models, settings and downloads are kept."}
                    >
                      <Button
                        icon="trash"
                        variant="danger"
                        disabled={!!serviceRemovalBlocked}
                        disabledReason={serviceRemovalBlocked}
                        onClick={() => {
                          setServiceRemovalError(null);
                          setConfirmServiceRemoval(true);
                        }}
                      >
                        Uninstall service
                      </Button>
                    </Setting>
                  </Panel>
                )}
              </div>
            </>
          )}
        </div>
      </main>
      <div className="toast-stack" aria-live="polite">
        {toasts.map((t) => (
          <div key={t.id} className={`toast ${t.error ? "error" : ""}`}>
            <Icon name={t.error ? "alert" : "check"} />
            <span>{t.text}</span>
            <button
              aria-label="Dismiss notification"
              onClick={() => setToasts((v) => v.filter((x) => x.id !== t.id))}
            >
              <Icon name="close" style={{ width: 12, height: 12 }} />
            </button>
          </div>
        ))}
      </div>
      {confirmServiceRemoval && (
        <div className={`service-removal-modal ${serviceRemoving ? "is-busy" : ""}`}>
          <Modal
            title="Uninstall runner service?"
            description="Remove startup before login and return to the app-managed runner."
            onClose={() => {
              if (!serviceRemoving) setConfirmServiceRemoval(false);
            }}
            footer={
              <>
                <Button
                  disabled={serviceRemoving}
                  onClick={() => setConfirmServiceRemoval(false)}
                >
                  Cancel
                </Button>
                <Button
                  variant="danger"
                  icon="trash"
                  busy={serviceRemoving}
                  disabled={!!serviceRemovalBlocked}
                  disabledReason={serviceRemovalBlocked}
                  onClick={() => void uninstallService()}
                >
                  {serviceRemoving ? "Uninstalling…" : "Uninstall service"}
                </Button>
              </>
            }
          >
            <div className="service-removal-copy" aria-busy={serviceRemoving}>
              <p>
                This removes the runner service and disables its startup before
                login. Your models, saved settings and downloads are kept.
              </p>
              <p>
                You can still start and stop the runner from the app afterward.
                Your system may ask you to approve removal.
              </p>
              {serviceRemovalError && (
                <Notice tone="warning">{serviceRemovalError}</Notice>
              )}
            </div>
          </Modal>
        </div>
      )}
      {pendingNavigation && (
        <Modal
          title="Save your settings?"
          description="You have unsaved changes. Save or discard them before leaving Settings."
          onClose={() => {
            pendingNavigationRef.current = null;
            setPendingNavigation(null);
          }}
          footer={
            <>
              <Button
                disabled={!!busy.settings}
                onClick={() => {
                  setSettingsDraft(structuredClone(settingsRef.current));
                  setSettingsSaveError(null);
                  showPage(pendingNavigation);
                }}
              >
                Discard changes
              </Button>
              <Button
                variant="primary"
                busy={!!busy.settings}
                disabled={!!busy.service}
                disabledReason="Wait for the boot startup update to finish."
                onClick={() => void saveSettings(pendingNavigation)}
              >
                Save changes
              </Button>
            </>
          }
        >
          <p className="guard-description">
            Close this dialog to keep editing your settings.
          </p>
          {settingsSaveError && (
            <Notice tone="warning">{settingsSaveError}</Notice>
          )}
        </Modal>
      )}
      {creatingProfile && (
        <Modal
          title="Create API profile"
          description="Select a target model. The profile supplies the alias exposed to clients."
          onClose={() => setCreatingProfile(false)}
          footer={
            <>
              <Button onClick={() => setCreatingProfile(false)}>Cancel</Button>
              <Button
                variant="primary"
                icon="plus"
                disabled={!profileModelPath}
                onClick={() => {
                  const model = availableModels.find(
                    (model) => model.path === profileModelPath,
                  );
                  if (model) createProfile(model);
                }}
              >
                Continue
              </Button>
            </>
          }
        >
          <Field label="Target model">
            <Select
              id="target-model"
              value={profileModelPath}
              onChange={(event) => setProfileModelPath(event.target.value)}
            >
              <option value="" disabled>
                Select a model…
              </option>
              {availableModels.map((model) => (
                <option key={model.path} value={model.path}>
                  {model.name} · {model.quantization || "GGUF"}
                </option>
              ))}
            </Select>
          </Field>
        </Modal>
      )}
      {editingProfile && (
        <ProfileEditor
          key={editingProfile.id}
          profile={editingProfile}
          settings={settings}
          library={library}
          busy={!!busy.settings}
          onSave={saveProfile}
          onDelete={
            profiles.some((p) => p.id === editingProfile.id)
              ? () => deleteProfile(editingProfile.id)
              : undefined
          }
          onClose={() => setEditingProfile(null)}
        />
      )}{" "}
      {detail && (
        <Modal
          title={detail.name}
          description="GGUF metadata"
          onClose={() => {
            if (!busy["delete-model"]) {
              setDetail(null);
              setConfirmModelDelete(false);
            }
          }}
          footer={
            <>
              {confirmModelDelete ? (
                <>
                  <Button
                    disabled={!!busy["delete-model"]}
                    onClick={() => setConfirmModelDelete(false)}
                  >
                    Cancel
                  </Button>
                  <Button
                    variant="danger"
                    icon="trash"
                    busy={!!busy["delete-model"]}
                    disabled={!!modelDeletionBlocked}
                    disabledReason={modelDeletionBlocked}
                    onClick={deleteModel}
                  >
                    Delete permanently
                  </Button>
                </>
              ) : (
                <>
                  {runtimeLocked && (
                    <Button
                      busy={!!busy.runner}
                      onClick={() =>
                        void action("runner", () => api.stopRunner())
                      }
                    >
                      Stop runner to delete
                    </Button>
                  )}
                  <Button
                    variant="danger"
                    icon="trash"
                    disabled={!!modelDeletionBlocked}
                    disabledReason={modelDeletionBlocked}
                    onClick={() => setConfirmModelDelete(true)}
                  >
                    Delete model
                  </Button>
                  <Button
                    onClick={() => {
                      setDetail(null);
                      setConfirmModelDelete(false);
                    }}
                  >
                    Done
                  </Button>
                </>
              )}
            </>
          }
        >
          {confirmModelDelete && (
            <Notice tone="warning" icon="alert">
              Delete this model file
              {detail.split ? " and all of its GGUF shards" : ""} permanently?
              API profiles that use it as their main or draft model will also be
              removed. This cannot be undone.
            </Notice>
          )}
          <dl className="model-detail-grid">
            <div>
              <dt>Quantization</dt>
              <dd>{detail.quantization || "Not available"}</dd>
            </div>
            <div>
              <dt>Size</dt>
              <dd>{bytes(detail.sizeBytes)}</dd>
            </div>
            <div>
              <dt>Architecture</dt>
              <dd>{detail.architecture || "Not available"}</dd>
            </div>
            <div>
              <dt>Model maximum context</dt>
              <dd>
                {detail.contextLength
                  ? number(detail.contextLength)
                  : "Not available"}
              </dd>
            </div>
            <div className="wide">
              <dt>Path</dt>
              <dd>{detail.path}</dd>
            </div>
            <div className="wide">
              <dt>API profiles</dt>
              <dd>
                {profiles
                  .filter(
                    (p) =>
                      p.modelPath === detail.path ||
                      p.draft?.modelPath === detail.path,
                  )
                  .map(
                    (p) =>
                      p.apiAlias +
                      (p.draft?.modelPath === detail.path ? " (draft)" : ""),
                  )
                  .join(", ") || "None"}
              </dd>
            </div>
          </dl>
          {detail.error && <Notice tone="warning">{detail.error}</Notice>}
        </Modal>
      )}
    </div>
  );
}
function AccessHealthPanel({
  transport,
  health,
  endpoint,
  busy,
  disabled,
  onCheck,
}: {
  transport: "https" | "lan";
  health?: RemoteHealthCheck;
  endpoint?: string | null;
  busy: boolean;
  disabled: boolean;
  onCheck: () => void;
}) {
  const checks: [string, boolean | null | undefined][] = [
    ["Listener", health?.listenerReady],
    ["API key authentication", health?.authenticationValid],
    ["Inference API", health?.upstreamReady],
  ];
  if (transport === "https")
    checks.push(
      ["TLS certificate", health?.tlsTrusted],
      ["Advertised hostname", health?.advertisedHostMatches],
    );
  const healthy =
    !!health && !health.error && checks.every(([, value]) => value !== false);
  return (
    <Panel
      title={`${transport === "https" ? "HTTPS" : "LAN"} connection health`}
      icon="activity"
      action={
        <Button
          small
          icon="refresh"
          busy={busy}
          disabled={disabled}
          disabledReason="Save this endpoint’s changed settings before checking it."
          onClick={onCheck}
        >
          {health ? "Recheck" : "Check now"}
        </Button>
      }
    >
      <div className="panel-body access-health-body">
        <div className="access-health-summary">
          <span className={`dot ${health ? (healthy ? "" : "red") : "gray"}`} />
          <strong>
            {health
              ? healthy
                ? "Local checks passed"
                : "Connection needs attention"
              : "Not checked yet"}
          </strong>
          {endpoint && <code>{endpoint}</code>}
        </div>
        <dl className="access-health-checks">
          {checks.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd
                className={
                  value === true
                    ? "success"
                    : value === false
                      ? "warning"
                      : "muted"
                }
              >
                {!health
                  ? "Not checked"
                  : value == null
                    ? "Not applicable"
                    : value
                      ? "Passed"
                      : "Failed"}
              </dd>
            </div>
          ))}
        </dl>
        {health?.error && <Notice tone="warning">{health.error}</Notice>}
        <p className="form-help">
          Tests run on this computer. Reachability from other devices or the
          internet is not tested.
          {health &&
            ` Last checked ${new Date(health.checkedAt).toLocaleTimeString()}.`}
        </p>
      </div>
    </Panel>
  );
}
function Meter({
  label,
  value,
  right,
}: {
  label: string;
  value: number | null | undefined;
  right: string;
}) {
  return (
    <div>
      <div className="meter-line">
        <span>{label}</span>
        <strong>{right}</strong>
      </div>
      <div className="meter">
        <i
          style={{
            width: `${Math.min(100, Math.max(0, value || 0))}%`,
            opacity: value == null ? 0 : 1,
          }}
        />
      </div>
    </div>
  );
}
