import { ChatReferenceProvider, type ChatReferenceDestination, type ChatReferenceTarget } from "./ChatReferences";
import { chatReferenceHref } from "./lib/chatReferences";
import { IMAGE_PROFILE_PREFIX, LEGACY_IMAGE_MODEL_PREFIX } from "./lib/imageProfiles";
import { availableChatConfigurations, configurationSelection, initialChatSelection, resolveChatConfiguration } from "./lib/chatModelSelection";
import { configurationModel } from "./lib/modelConfigurations";
import { ActivityIndicator } from "./ActivityIndicator";
import { ToolIcon } from "./ToolIcon";
import { markChatRead, updateChatIndicators, useChatIndicators } from "./lib/chatIndicators";
import { BrandMark } from "./BrandMark";
import { Spinner } from "./Spinner";
import { supportedReasoningEffort } from "./lib/modelReasoning";
import { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, isNative, listenAgentEvents, type NativeAttachmentFile } from "./lib/bridge";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { nativeDropPlatform, nativeFileDropInside, nativeFileDropPoint, type NativeDropViewport } from "./lib/nativeFileDrop";
import { artifactDataFile, rememberAttachmentPath } from "./lib/chatAttachments";
import { ChatArtifact } from "./ChatArtifact";
import { copyText } from "./lib/remoteChatTransport";
import type { Settings, ScannedModel, BootIssue, ImageCatalogEntry } from "./lib/types";
import type {
  AgentApproval,
  AgentConfig,
  AgentEstimate,
  AgentEvent,
  ActiveWork,
  AgentMessage,
  AgentSession,
  AgentProject,
} from "./lib/agent";
import {
  agentIsWorking,
  approvalPreview,
  toolEventLabel,
  sessionLabel,
  verifyPermissionChange,
} from "./lib/agent";
import { isAutoContext, resolveModelContext } from "./lib/modelContext";
import { Icon } from "./icons";
import {
  Badge,
  Button,
  Empty,
  Field,
  Modal,
  Notice,
  Select,
  bytes,
} from "./ui";
import { ChatModelPicker } from "./ChatModelPicker";
import { ContextUsage } from "./ContextUsage";
import { Disclosure } from "./Disclosure";
import { ChatTranscript, type ChatTranscriptScrollControl } from "./ChatTranscript";
import { TranscriptScrollIntent, TRANSCRIPT_END_TOLERANCE, transcriptWheelPixels, transcriptInputTargetsEnd, transcriptReceivesWheel } from "./lib/transcriptScroll";
import { AgentModelDialog } from "./AgentModelDialog";
import { Presence } from "./Presence";
import { RunnerControls } from "./RunnerControls";
import { ChatSessionMenu } from "./ChatSessionMenu";
import { ProjectEditor } from "./ProjectEditor";
import { SidebarTitle } from "./SidebarTitle";
import { SidebarSearchHeader } from "./SidebarSearchHeader";
import { useChatProjectDrag } from "./useChatProjectDrag";
import { ChatDragPreview } from "./ChatDragPreview";
import { ActionMenu } from "./ActionMenu";
import { showNativeActionMenu, type ActionMenuItem } from "./lib/actionMenu";
import type { AgentExternalModel, AgentExternalModelInput } from "./lib/agent";
export { ChatMarkdown as Markdown } from "./ChatMarkdown";
import "./workspaces.css";
import "./harness.css";

const errorText = (error: unknown) =>
  error instanceof Error ? error.message : String(error);
// Keep unsent session drafts when moving to another page in the desktop app.
const SESSION_DRAFTS = new Map<string, string>();
const SESSION_ATTACHMENTS = new Map<string, File[]>();
const SESSION_SCROLL = new Map<string, {top: number; atBottom: boolean}>();
const PROJECT_EXPANSION = new Map<string, boolean>();
const SIDEBAR_GROUP_EXPANSION = new Map<string, boolean>();
const NEW_CHAT_KEY = "__new_chat__";
let pendingChatDraft: AgentSession | null = null;
const MAX_ATTACHMENT_BYTES = 10 * 1024 * 1024;
const MAX_ATTACHMENTS = 6;
const isImageEditInput = (file: File) => ["image/png", "image/jpeg"].includes(file.type) || /\.(png|jpe?g)$/i.test(file.name);
function attachmentUpload(file: File) {
  return new Promise<{fileName: string; dataBase64: string}>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(`Could not read ${file.name}.`));
    reader.onload = () => {
      const url = String(reader.result || "");
      const dataBase64 = url.slice(url.indexOf(",") + 1);
      if (!dataBase64) reject(new Error(`Could not read ${file.name}.`));
      else resolve({fileName: file.name, dataBase64});
    };
    reader.readAsDataURL(file);
  });
}
let preferDraft = false;

export function Harness({
  native,
  settings,
  library,
  running,
  runnerBusy,
  onRefreshRunner,
  runner,
  runnerService,
  runnerOperation,
  onNotify,
  sidebarOpen = true,
  onDiscover,
  onEditInternalModel,
  internalProfileEditBlockedReason,
  remote = false,
  externalModelsSnapshot,
  remoteDeviceName,
  deviceName,
  remoteControlsRef,
  onRemoteViewChange,
  runnerModels,
  imageModels = [],
  imageRuntimeReady = false,
  navigationSessionId,
  onNavigateSession,
  newChatRequest,
  onNewChatRequestHandled,
  onOpenChatReference,
}: {
  onOpenChatReference?: (destination: ChatReferenceDestination) => boolean | void;
  navigationSessionId?: string | null;
  onNavigateSession?: (id: string | null) => void;
  newChatRequest?: {id: number; text: string} | null;
  onNewChatRequestHandled?: (id: number) => void;
  remoteDeviceName?: string;
  deviceName?: string;
  remoteControlsRef?: import("react").Ref<{newChat: () => void}>;
  onRemoteViewChange?: (view: {title: string; project: string; canCreate: boolean}) => void;
  runnerModels?: import("./lib/types").RunnerModel[];
  imageModels?: ImageCatalogEntry[];
  imageRuntimeReady?: boolean;
  onDiscover?: () => void;
  onEditInternalModel?: (alias: string) => void;
  internalProfileEditBlockedReason?: string;
  remote?: boolean;
  externalModelsSnapshot?: AgentExternalModel[];
  sidebarOpen?: boolean;
  native: boolean;
  settings: Settings;
  library: ScannedModel[];
  running: boolean;
  runnerBusy: boolean;
  onRefreshRunner?: () => void | Promise<void>;
  runner?: import("./lib/types").AppSnapshot["runner"] | null;
  runnerService?: import("./lib/types").SystemServiceStatus | null;
  runnerOperation?: "starting" | "stopping" | null;
  onNotify: (text: string, error?: boolean) => void;
}) {
  const profiles = useMemo(() => availableChatConfigurations(settings.modelProfiles, library), [settings.modelProfiles, library]);
  const imageProfiles = settings.imageProfiles ?? [];
  const imageOptions = imageModels.filter(model => !model.repairNeeded).flatMap(model =>
    imageProfiles.filter(profile => profile.imageModelId === model.id)
      .sort((a, b) => Number(!!b.isDefault) - Number(!!a.isDefault))
      .map(profile => ({profile, model})),
  );
  const profileLabel = (item: Pick<Settings["modelProfiles"][number], "apiAlias" | "name">) =>
    item.name || item.apiAlias;
  const [sessions, setSessions] = useState<AgentSession[]>([]);
  const [projects, setProjects] = useState<AgentProject[]>([]);
  const [chatQuery, setChatQuery] = useState("");
  const [projectsExpanded, setProjectsExpanded] = useState(() => SIDEBAR_GROUP_EXPANSION.get("projects") ?? true);
  const [recentsExpanded, setRecentsExpanded] = useState(() => SIDEBAR_GROUP_EXPANSION.get("recents") ?? true);
  const [projectEditor, setProjectEditor] = useState<AgentProject | "new" | null>(null);
  const [deleteProject, setDeleteProject] = useState<AgentProject | null>(null);
  const [projectMenu, setProjectMenu] = useState<{id: string; x: number; y: number; trigger?: HTMLButtonElement} | null>(null);
  const [draggedChat, setDraggedChat] = useState<string | null>(null);
  const [dropProject, setDropProject] = useState<string | null>(null);
  const [expandedProjects, setExpandedProjects] = useState<Record<string, boolean>>(() => Object.fromEntries(PROJECT_EXPANSION));
  const chatIndicators = useChatIndicators(native && remote);
  const deletedChats = useRef(new Set<string>());
  const listEpoch = useRef(0);
  const [externalModels, setExternalModels] = useState<AgentExternalModel[]>(
    []
  );
  useEffect(() => {
    if (externalModelsSnapshot) setExternalModels(externalModelsSnapshot);
  }, [externalModelsSnapshot]);
  const [modelDialogOpen, setModelDialogOpen] = useState(false);
  const [editingModel, setEditingModel] = useState<AgentExternalModel | null>(
    null
  );
  const [chatMenu, setChatMenu] = useState<{
    id: string;
    x: number;
    y: number;
    trigger?: HTMLButtonElement;
  } | null>(null);
  const [renameChat, setRenameChat] = useState<AgentSession | null>(null);
  const [renameTitle, setRenameTitle] = useState("");
  const [deleteChat, setDeleteChat] = useState<AgentSession | null>(null);
  const routeControlled = !remote && navigationSessionId !== undefined;
  const initialSessionPublished = useRef(false);
  const routeControlledRef = useRef(routeControlled);
  routeControlledRef.current = routeControlled;
  const [selected, setSelected] = useState<string | null>(() => routeControlled ? navigationSessionId ?? null : null);
  useEffect(() => {
    if (remote || routeControlled || !selected || initialSessionPublished.current) return;
    initialSessionPublished.current = true;
    onNavigateSession?.(selected);
  }, [remote, routeControlled, selected, onNavigateSession]);
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  const [savedSession, setSession] = useState<AgentSession | null>(null);
  const [pendingChat, setPendingChat] = useState<AgentSession | null>(pendingChatDraft);
  useEffect(() => { pendingChatDraft = pendingChat; }, [pendingChat]);
  const draftTemplate = useRef<AgentSession | null>(null);
  const draftMode = useRef(routeControlled ? !navigationSessionId : preferDraft);
  const baseSession = selected ? savedSession : pendingChat && initialChatSelection(
    pendingChat, profiles, imageOptions.map(item => item.profile), externalModels[0]?.id,
  );
  const session = useMemo(() => {
    if (!baseSession) return null;
    const {profile, imageProfile} = resolveChatConfiguration(baseSession, settings.modelProfiles, settings.imageProfiles ?? []);
    return {...baseSession,
      profileId: baseSession.externalModelId ? null : baseSession.profileId || profile?.id || imageProfile?.id || null,
      profileAlias: profile?.apiAlias || (imageProfile ? IMAGE_PROFILE_PREFIX + imageProfile.apiAlias : baseSession.profileAlias),
      config: {...baseSession.config, ...settings.chat},
    };
  }, [selected, savedSession, pendingChat, baseSession?.profileId, baseSession?.profileAlias, baseSession?.externalModelId,
    settings.modelProfiles, settings.imageProfiles, settings.chat]);
  const selectedProject = selected ? session?.projectId ?? sessions.find(item => item.id === selected)?.projectId : undefined;
  useEffect(() => {
    if (!selectedProject) return;
    PROJECT_EXPANSION.set(selectedProject, true);
    setExpandedProjects(current => current[selectedProject] ? current : {...current, [selectedProject]: true});
  }, [selectedProject]);
  const [sendError, setSendError] = useState<string | null>(null);
  const [estimate, setEstimate] = useState<AgentEstimate | null>(null);
  const [approval, setApproval] = useState<AgentApproval | null>(null);
  const [busy, setBusy] = useState(false);
  const gate = useRef(false);
  const [loaded, setLoaded] = useState(!native);
  const [error, setError] = useState<string | null>(null);
  const [storageIssue, setStorageIssue] = useState<BootIssue | null>(null);
  const [text, setText] = useState(() => SESSION_DRAFTS.get(selected || NEW_CHAT_KEY) || "");
  const drafts = useRef(SESSION_DRAFTS);
  const draftSession = useRef<string | null>(null);
  const textRef = useRef(text);
  // The next send replaces this message. The interrupted draft waits in `drafts`,
  // and its files under the chat's own key, until the edit ends. `draftSession` is
  // null meanwhile, so leaving the chat or the page never saves the edit over it.
  const [editing, setEditing] = useState<string | null>(null);
  textRef.current = text;
  const [activeWork, setActiveWork] = useState<ActiveWork | null>(null);
  const [workingLabel, setWorkingLabel] = useState("Working");
  const [fullAccessConfirm, setFullAccessConfirm] = useState(false);
  const transcript = useRef<HTMLDivElement>(null);
  const transcriptScroll = useRef<ChatTranscriptScrollControl | null>(null);
  const transcriptIntent = useRef(new TranscriptScrollIntent());
  const transcriptTouchY = useRef<number | null>(null);
  const transcriptEndFrame = useRef<number | null>(null);
  const [showScrollToBottom, setShowScrollToBottom] = useState(false);
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const refreshEpoch = useRef(0);
  const fileInput = useRef<HTMLInputElement>(null);
  const fileDropHost = useRef<HTMLElement>(null);
  const fileDragDepth = useRef(0);
  const [fileDragOver, setFileDragOver] = useState(false);
  const [pickingAttachments, setPickingAttachments] = useState(false);
  const messageInput = useRef<HTMLTextAreaElement>(null);
  const [, updateAttachmentDraft] = useState(0);
  const attachmentKey = (selected || NEW_CHAT_KEY) + (editing ? ":edit" : "");
  const attachments = SESSION_ATTACHMENTS.get(attachmentKey) || [];
  const saveAttachments = (key: string, files: File[]) => {
    if (files.length) SESSION_ATTACHMENTS.set(key, files);
    else SESSION_ATTACHMENTS.delete(key);
    updateAttachmentDraft(revision => revision + 1);
  };
  const isWorking = agentIsWorking(session?.status);
  useEffect(() => {
    const read = () => {
      if (session?.id === selected && !document.hidden && document.hasFocus()) markChatRead(session.id);
    };
    read();
    window.addEventListener("focus", read);
    document.addEventListener("visibilitychange", read);
    return () => { window.removeEventListener("focus", read); document.removeEventListener("visibilitychange", read); };
  }, [selected, session, chatIndicators]);

  const externalModel = externalModels.find(
    (item) => item.id === session?.externalModelId
  );
  const usesExternal = !!session?.externalModelId;
  const sessionAlias = session?.profileAlias || "";
  const selection = session ? resolveChatConfiguration(session, settings.modelProfiles, imageProfiles) : {};
  const imageProfile = selection.imageProfile;
  const usesImageModel = !usesExternal && (!!imageProfile || sessionAlias.startsWith(IMAGE_PROFILE_PREFIX) || sessionAlias.startsWith(LEGACY_IMAGE_MODEL_PREFIX));
  const imageModel = imageModels.find(model => model.id === imageProfile?.imageModelId && !model.repairNeeded);
  const profile = selection.profile;
  const showStartProvider = remote && !!(profile || imageProfile);
  const model = profile ? configurationModel(profile, library) : undefined;
  const autoContext = !!profile && isAutoContext(profile, settings.contextSize);
  const configuredContext = usesExternal
    ? externalModel?.contextTokens || null
    : profile
    ? resolveModelContext(profile, settings.contextSize, model)
    : null;
  const allocatedContext = session?.usage.contextUsageCurrent !== false ? session?.usage.contextLimitTokens : undefined;
  const residentContext = (alias: string) => {
    const size = runnerModels?.find(item => item.id === alias && ["loaded", "running"].includes(item.state))?.contextSize;
    return typeof size === "number" && size >= 512 ? size : null;
  };
  const context = (typeof allocatedContext === "number" && allocatedContext >= 512 ? allocatedContext : null)
    ?? (profile ? residentContext(profile.apiAlias) : null)
    ?? configuredContext;
  const modelAvailable = usesExternal ? !!externalModel : usesImageModel ? !!imageModel
    : !!profile && profiles.some(item => item.id === profile.id);
  const localImageInput = (projectorPath?: string | null) => !!projectorPath &&
    library.some(item => item.path === projectorPath && item.capabilities?.imageInput === true);
  const hasMessage = !!text.trim() || attachments.length > 0;
  const imageSendBlock = !usesImageModel ? undefined
    : !imageProfile ? "The selected model is unavailable. Select another model."
    : !imageModel ? "Download this model again or select another model."
    : !imageRuntimeReady ? "The image generation runtime is unavailable."
    : attachments.length && !imageModel.supportsEdit ? "This model uses text prompts. Remove the attachment or select an image editing model."
    : attachments.length > 1 || attachments.some(file => !isImageEditInput(file)) ? "Attach one PNG or JPEG to edit."
    : !text.trim() ? "Enter an image prompt." : undefined;
  const addAttachments = (files: File[]) => {
    const all = [...(SESSION_ATTACHMENTS.get(attachmentKey) || []), ...files];
    if (usesImageModel && (!imageModel?.supportsEdit || all.length > 1 || all.some(file => !isImageEditInput(file)))) {
      onNotify(imageModel?.supportsEdit ? "Attach one PNG or JPEG to edit." : "This model uses text prompts.", true);
      return;
    }
    if (all.length > MAX_ATTACHMENTS || all.reduce((total, file) => total + file.size, 0) > MAX_ATTACHMENT_BYTES) {
      onNotify("Attach up to six files totaling 10 MiB per message.", true);
      return;
    }
    if (files.some(file => file.size === 0)) { onNotify("Empty files cannot be attached.", true); return; }
    saveAttachments(attachmentKey, all);
  };
  const receiveNativeAttachments = (values: NativeAttachmentFile[]) => {
    if (!values.length) return;
    const files = values.map(value => { const file = artifactDataFile(value); rememberAttachmentPath(file, value.path); return file; });
    addAttachments(files);
  };
  const attachmentActions = useRef({busy: false, add: receiveNativeAttachments, notify: onNotify});
  attachmentActions.current = {busy: busy || isWorking || !native, add: receiveNativeAttachments, notify: onNotify};
  useEffect(() => {
    if (!isNative() || remote) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let unlistenScale: (() => void) | undefined;
    const webview = getCurrentWebview();
    const nativeWindow = getCurrentWindow();
    const platform = nativeDropPlatform(navigator.userAgent);
    let viewport: NativeDropViewport | null = null;
    let pendingMetrics: Promise<NativeDropViewport | null> = Promise.resolve(null);
    let hover: {x: number; y: number} | null = null;
    let metricsSequence = 0;
    const contains = (position: {x: number; y: number}, geometry = viewport) => nativeFileDropInside(
      nativeFileDropPoint(position, platform, {width: window.innerWidth, height: window.innerHeight}, geometry, window.devicePixelRatio),
      fileDropHost.current?.getBoundingClientRect(),
    );
    const updateHover = () => { if (!disposed) setFileDragOver(!!hover && !attachmentActions.current.busy && contains(hover)); };
    const refreshMetrics = () => {
      const request = ++metricsSequence;
      pendingMetrics = Promise.all([webview.size(), nativeWindow.scaleFactor()]).then(([size, scaleFactor]) => {
        const geometry = {physicalWidth: size.width, physicalHeight: size.height, scaleFactor};
        if (!disposed && request === metricsSequence) {
          viewport = geometry;
          updateHover();
        }
        return geometry;
      }).catch(() => null); // The initial fallback still supports an unzoomed native view.
      return pendingMetrics;
    };
    const resized = () => { viewport = null; void refreshMetrics(); };
    void refreshMetrics();
    window.addEventListener("resize", resized);
    window.addEventListener("focus", resized);
    void nativeWindow.onScaleChanged(resized).then(stop => { if (disposed) stop(); else unlistenScale = stop; }).catch(() => { /* Enter refreshes monitor metrics as well. */ });
    void webview.onDragDropEvent(({payload}) => {
      if (payload.type === "leave") { hover = null; setFileDragOver(false); return; }
      if (payload.type === "drop") {
        hover = null; setFileDragOver(false);
        if (attachmentActions.current.busy) return;
        const receive = attachmentActions.current.add;
        // A drop may immediately follow a resize/monitor transition. Wait for
        // current native geometry before accepting it, without per-move IPC.
        void (async () => {
          let request = refreshMetrics();
          // A newer resize/scale event can supersede this request while it is
          // in flight. Accept only a settled current geometry, with a bounded
          // retry count rather than waiting indefinitely during resize storms.
          for (let attempt = 0; attempt < 4; attempt++) {
            const geometry = await request;
            if (disposed) return;
            if (request !== pendingMetrics) { request = pendingMetrics; continue; }
            if (contains(payload.position, geometry)) await api.chatReadAttachments(payload.paths).then(receive);
            return;
          }
          throw new Error("Drop the files again once the window has finished resizing.");
        })().catch(error => attachmentActions.current.notify(errorText(error), true));
      } else {
        hover = payload.position;
        updateHover();
        if (payload.type === "enter") void refreshMetrics();
      }
    }).then(stop => { if (disposed) stop(); else unlisten = stop; }).catch(error => attachmentActions.current.notify(errorText(error), true));
    return () => { disposed = true; unlisten?.(); unlistenScale?.(); window.removeEventListener("resize", resized); window.removeEventListener("focus", resized); };
  }, [remote]);
  const nativeToolsReady =
    !!session &&
    [
      session.config.projectFiles,
      session.config.editFiles,
      session.config.shell,
      session.config.internet,
    ].every((value) => typeof value === "boolean");
  const inferenceReady = running && !runnerBusy && !runnerOperation && ["ready", "running"].includes(runner?.state || "");
  const canInfer =
    usesImageModel ? inferenceReady && !imageSendBlock : nativeToolsReady && modelAvailable && (usesExternal || inferenceReady);
  const refreshModels = useCallback(async () => {
    if (native) setExternalModels(await api.agentExternalModels());
  }, [native]);
  const externalId = externalModel?.id;
  useEffect(() => {
    if (!native || !externalId) return;
    let disposed = false, inFlight = false;
    const refresh = () => {
      if (disposed || inFlight || document.visibilityState === "hidden") return;
      inFlight = true;
      void api.agentRefreshExternalModel(externalId)
        .then(() => {if (!disposed) return refreshModels();})
        .catch(() => {}) // A temporary metadata outage must not interrupt chat.
        .finally(() => {inFlight = false;});
    };
    refresh();
    const timer = window.setInterval(refresh, 60000);
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", refresh);
    return () => {disposed = true;clearInterval(timer);window.removeEventListener("focus",refresh);document.removeEventListener("visibilitychange",refresh);};
  }, [native, externalId, refreshModels]);

  const refreshList = useCallback(async () => {
    if (!native) return;
    const epoch = ++listEpoch.current;
    const [received, receivedProjects] = await Promise.all([api.agentSessions(), api.agentProjects()]);
    if (epoch !== listEpoch.current) return;
    const list = received.filter((item) => !deletedChats.current.has(item.id));
    updateChatIndicators(list);
    setSessions(list);
    setProjects(receivedProjects);
    setLoaded(true);
    setSelected((current) =>
      routeControlledRef.current ? current : draftMode.current ? null : current && list.some((item) => item.id === current)
        ? current
        : list[0]?.id || null
    );
    return list;
  }, [native]);
  const refreshSession = useCallback(
    async (id: string, includeEstimates = true, incremental = false) => {
      // A completion from another chat must not invalidate the request that
      // is opening the currently selected conversation.
      if (selectedRef.current !== id) return;
      const epoch = ++refreshEpoch.current;
      const previous = sessionRef.current;
      let start = -1;
      if (incremental && previous?.id === id) {
        for (let i = previous.messages.length - 1; i >= 0; i--) {
          const role = previous.messages[i].role;
          if (role === "user" || role === "tool") { start = i; break; }
        }
      }
      const anchor = previous?.messages[start]?.id;
      const values = await Promise.all([
        api.agentSession(id, anchor),
        api.agentPendingApproval(id),
      ]);
      if (selectedRef.current !== id || epoch !== refreshEpoch.current) return;
      const fresh = values[0];
      const boundary = anchor && previous && fresh.messages.length
        ? previous.messages.findIndex(message => message.id === fresh.messages[0].id)
        : -1;
      const merged = previous && boundary > 0
        ? {...fresh, contextSummary: previous.contextSummary, messages: [...previous.messages.slice(0, boundary), ...fresh.messages]}
        : fresh;
      setSession(merged);
      setApproval(values[1]);
      setSessions((current) =>
        current.map((item) => (item.id === id ? {...fresh, messages: [], contextSummary: "", toolIcons: undefined} : item))
      );
      if (includeEstimates) {
        const cost = await api.agentEstimate(id);
        if (selectedRef.current === id && epoch === refreshEpoch.current) {
          setEstimate(cost);
        }
      }
    },
    []
  );
  const report = useCallback((error: unknown) => {
    const text = errorText(error);
    setError(text);
    onNotify(text, true);
    if (native && !remote) void api.chatStorageAccess().then(report => setStorageIssue(report.issues[0] || null)).catch(() => {});
  }, [onNotify, native, remote]);
  useEffect(() => {
    if (!storageIssue || remote) return;
    let active = true;
    let pending = false;
    const refreshAccess = async () => {
      if (pending || document.hidden) return;
      pending = true;
      try {
        const report = await api.chatStorageAccess();
        if (active && !report.issues.length) {
          setStorageIssue(null);
          setError(null);
          await Promise.all([refreshList(), refreshModels()]);
          if (selectedRef.current) await refreshSession(selectedRef.current);
        }
      } catch { /* Keep the last confirmed access problem visible. */ }
      finally { pending = false; }
    };
    const timer = window.setInterval(() => void refreshAccess(), 4000);
    window.addEventListener("focus", refreshAccess);
    return () => { active = false; clearInterval(timer); window.removeEventListener("focus", refreshAccess); };
  }, [storageIssue, remote, refreshList, refreshModels, refreshSession]);
  useEffect(
    () => () => {
      if (draftSession.current)
        drafts.current.set(draftSession.current, textRef.current);
    },
    []
  );
  useEffect(() => {
    if (native) {
      void refreshList().catch(report);
      void refreshModels().catch(report);
      void api.agentDraft().then(draft => {
        draftTemplate.current = draft;
        setPendingChat(current => current || draft);
      }).catch(report);
    }
  }, [native, refreshList, refreshModels, report]);
  useEffect(() => {
    if (!routeControlled) return;
    draftMode.current = preferDraft = !navigationSessionId;
    setSelected(navigationSessionId ?? null);
  }, [routeControlled, navigationSessionId]);
  useEffect(() => {
    if (draftSession.current)
      drafts.current.set(draftSession.current, textRef.current);
    draftSession.current = selected || NEW_CHAT_KEY;
    setText(drafts.current.get(selected || NEW_CHAT_KEY) || "");
    setEditing(null);
    ++refreshEpoch.current;
    setSession(current => current?.id === selected ? current : null);
    setSendError(null);
    setActiveWork(null);
    setWorkingLabel("Working");
    setApproval(null);
    setEstimate(null);
    setError(null);
    transcriptIntent.current.setFollowing(true);
    setShowScrollToBottom(false);
    if (selected && native) void refreshSession(selected).catch(report);
  }, [selected, native, refreshSession, report]);
  useEffect(() => {
    if (!native || selected || !pendingChat) return;
    let cancelled = false;
    const draft = {...pendingChat, config: {...pendingChat.config, ...settings.chat}, profileAlias: session?.profileAlias || "",
      profileId: session?.profileId || null, externalModelId: session?.externalModelId || null};
    void api.agentEstimate(null, draft)
      .then((cost) => { if (!cancelled) setEstimate(cost); })
      .catch(error => { if (!cancelled) report(error); });
    return () => { cancelled = true; };
  }, [native, selected, pendingChat, session?.profileId, session?.profileAlias, session?.externalModelId, settings.chat, report]);
  useEffect(() => {
    if (!native || !selected) return;
    let cancelled = false;
    void api.agentEstimate(selected).then(cost => { if (!cancelled && selectedRef.current === selected) setEstimate(cost); }).catch(error => { if (!cancelled) report(error); });
    return () => { cancelled = true; };
  }, [native, selected, settings.chat, report]);
  useEffect(() => {
    if (!native || !selected) return;
    let inFlight = false;
    const timer = window.setInterval(() => {
      if (inFlight || !agentIsWorking(sessionRef.current?.status)) return;
      inFlight = true;
      void refreshSession(selected, false, true)
        .catch(report)
        .finally(() => {
          inFlight = false;
        });
    }, 1500);
    return () => clearInterval(timer);
  }, [native, selected, refreshSession, report]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let streamTimer: ReturnType<typeof setTimeout> | undefined;
    const queueRefresh = (id: string, full = false, reload = false) => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        void refreshSession(id, full, !reload).catch(report);
        if (full) void refreshList().catch(report);
      }, 70);
    };
    void listenAgentEvents((event: AgentEvent) => {
      if (event.kind === "session_changed") {
        void refreshModels().catch(report);
        void refreshList().then((items) => {
          const id = event.sessionId || selectedRef.current;
          if (id && id === selectedRef.current && items?.some((item) => item.id === id))
            void refreshSession(id, true).catch(report);
        }).catch(report);
        return;
      }
      if (selectedRef.current !== event.sessionId) {
        if (event.kind === "status" || event.kind === "error")
          void refreshList().catch(report);
        return;
      }
      if (
        event.kind === "delta" ||
        event.kind === "reasoning" ||
        event.kind === "tool_delta" ||
        event.kind === "context" || event.kind === "prompt_progress" || event.kind === "image_progress"
      ) {
        if (!streamTimer)
          streamTimer = setTimeout(() => {
            streamTimer = undefined;
            void refreshSession(event.sessionId, false, true).catch(report);
          }, 120);
        // Occupancy arrives independently of content or reasoning; preserve
        // the current work indicator while sharing the stream refresh batch.
        if (event.kind === "context" || event.kind === "image_progress") return;
        const kind = event.kind === "prompt_progress" ? "idle" : event.kind === "reasoning"
          ? "reasoning" : event.kind === "tool_delta" ? "tool" : "response";
        setActiveWork(current => current?.kind === kind ? current : {kind});
        if (event.kind === "prompt_progress") { setWorkingLabel("Loading"); return; }
        setWorkingLabel(
          event.kind === "reasoning"
            ? "Thinking"
            : event.kind === "tool_delta"
            ? "Preparing a tool call"
            : "Responding"
        );
      } else if (event.kind === "notice") {
        if (event.text && !event.text.startsWith("Context limit is unknown."))
          onNotify(event.text, true);
      } else if (event.kind === "approval") {
        setApproval(event.approval || null);
        setWorkingLabel("Waiting for approval");
        queueRefresh(event.sessionId);
      } else {
        if (
          [
            "tool_start",
            "integration_setup_waiting",
            "tool_result",
            "usage",
            "compaction",
            "compaction_start",
            "model_loading",
            "model_ready",
            "status",
          ].includes(event.kind)
        ) {
          clearTimeout(streamTimer);
          streamTimer = undefined;
          if (event.kind === "tool_start") {
            setWorkingLabel(toolEventLabel(event.text));
            let callId: string | undefined;
            try { const value = JSON.parse(event.text || "{}"); if (typeof value.id === "string") callId = value.id; } catch { /* Older event payload. */ }
            setActiveWork({kind: "tool", callId});
          }
          if (event.kind === "integration_setup_waiting") setWorkingLabel("Waiting for integration setup");
          if (event.kind === "tool_result" || event.kind === "usage") setActiveWork({kind: "idle"});
          if (event.kind === "compaction_start") {
            setWorkingLabel("Compacting conversation");
            setActiveWork({kind: "idle"});
          }
          if (event.kind === "compaction") setWorkingLabel("Working");
          if (event.kind === "model_loading") { setWorkingLabel("Loading model"); setActiveWork({kind: "idle"}); }
          if (event.kind === "model_ready") { setWorkingLabel("Working"); void refreshModels().catch(report); }
          const finished =
            event.kind === "status" &&
            ["finished", "cancelled"].includes(event.text || "");
          if (finished) setActiveWork(null);
          if (event.kind === "status" && event.text === "running") setWorkingLabel("Working");
          queueRefresh(
            event.sessionId,
            finished || ["compaction", "usage", "tool_result"].includes(event.kind),
            finished
          );
        }
        if (event.kind === "error" && event.text !== "Cancelled") {
          report(event.text || "Agent request failed.");
          queueRefresh(event.sessionId, true, true);
        }
      }
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(report);
    return () => {
      disposed = true;
      unlisten?.();
      clearTimeout(timer);
      clearTimeout(streamTimer);
    };
  }, [native, refreshList, refreshModels, refreshSession, report, onNotify]);
  useEffect(() => {
    if (!remote) return;
    const sync = () => {
      void refreshList().catch(report);
      void refreshModels().catch(report);
      if (selectedRef.current) void refreshSession(selectedRef.current, true).catch(report);
    };
    window.addEventListener("h-studio-chat-resync", sync);
    return () => window.removeEventListener("h-studio-chat-resync", sync);
  }, [remote, refreshList, refreshModels, refreshSession, report]);
  const restoredScroll = useRef<string | null>(null);
  const requestTranscriptEnd = useCallback(() => {
    if (!transcriptIntent.current.following) return;
    const alignEnd = () => {
      const node = transcript.current;
      if (!node) return false;
      const measured = transcriptScroll.current ? transcriptScroll.current.scrollToEnd() : true;
      if (!transcriptScroll.current) node.scrollTo({top: node.scrollHeight, behavior: "instant"});
      return measured;
    };
    // Commit-follow also runs before paint. A pending settling frame must not
    // delay a new streamed chunk by a frame or let it grow below the viewport.
    if (transcriptEndFrame.current !== null) {alignEnd(); return;}
    let previousHeight = -1;
    let settledFrames = 0;
    const settle = () => {
      transcriptEndFrame.current = null;
      const scroller = transcript.current;
      if (!scroller || !transcriptIntent.current.following) return;
      // Dynamic virtual rows must be rendered and measured before the final
      // position is known. Never smooth-scroll across their estimated heights:
      // that suppresses intermediate measurements in the virtualizer.
      const measured = alignEnd();
      const height = scroller.scrollHeight;
      const atEnd = height - scroller.clientHeight - scroller.scrollTop <= TRANSCRIPT_END_TOLERANCE;
      settledFrames = measured && atEnd && height === previousHeight ? settledFrames + 1 : 0;
      previousHeight = height;
      if (settledFrames >= 2) {
        transcriptIntent.current.finishJump();
        return;
      }
      transcriptEndFrame.current = requestAnimationFrame(settle);
    };
    settle();
  }, []);
  const setTranscriptFollowing = useCallback((following: boolean) => {
    transcriptIntent.current.setFollowing(following);
    if (!following) {
      if (transcriptEndFrame.current !== null) cancelAnimationFrame(transcriptEndFrame.current);
      transcriptEndFrame.current = null;
      transcriptScroll.current?.cancelPendingScroll();
    }
  }, []);
  const scrollToLatest = useCallback(() => {
    transcriptIntent.current.beginJump();
    requestTranscriptEnd();
  }, [requestTranscriptEnd]);
  const userTranscriptScroll = useCallback((direction: "backward" | "forward") => {
    if (direction === "backward") setTranscriptFollowing(false);
    else {
      const following = transcriptIntent.current.following;
      if (!following) transcriptScroll.current?.cancelPendingScroll();
      transcriptIntent.current.userScroll(direction);
      const node = transcript.current;
      if (node && !following && node.scrollHeight - node.clientHeight - node.scrollTop <= TRANSCRIPT_END_TOLERANCE &&
        transcriptIntent.current.observeScroll(0))
        requestTranscriptEnd();
    }
  }, [requestTranscriptEnd, setTranscriptFollowing]);
  useEffect(() => () => {
    if (transcriptEndFrame.current !== null) cancelAnimationFrame(transcriptEndFrame.current);
    transcriptEndFrame.current = null;
  }, []);
  useLayoutEffect(() => {
    const scroller = transcript.current;
    if (!scroller || !session?.id || restoredScroll.current === session.id) return;
    restoredScroll.current = session.id;
    const position = SESSION_SCROLL.get(session.id);
    setTranscriptFollowing(position?.atBottom ?? true);
    if (transcriptIntent.current.following) scrollToLatest();
    else if (transcriptScroll.current) transcriptScroll.current.scrollToOffset(position?.top || 0, {behavior: "instant"});
    else scroller.scrollTop = position?.top || 0;
    setShowScrollToBottom(scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > 160);
  }, [session?.id, scrollToLatest, setTranscriptFollowing]);
  useEffect(() => {
    const scroller = transcript.current;
    if (!scroller) return;
    // Keep the newest message in view as the window/sidebar changes width.
    // A reader who has scrolled up retains control of the transcript.
    const observer = new ResizeObserver(() => {
      // Use the transcript's controller when present, so viewport/keyboard
      // resizing preserves end-follow in the same measured coordinate system.
      if (transcriptIntent.current.following) requestTranscriptEnd();
      setShowScrollToBottom(scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > 160);
    });
    observer.observe(scroller);
    if (scroller.firstElementChild)
      observer.observe(scroller.firstElementChild);
    const scrollIntent = (event: Event) => {
      if (event.target !== scroller) return;
      const detail = (event as CustomEvent<{axis: string; direction: "backward" | "forward"; offset: number}>).detail;
      if (detail?.axis !== "vertical") return;
      userTranscriptScroll(detail.direction);
      if (detail.direction === "forward" && detail.offset >= scroller.scrollHeight - scroller.clientHeight - TRANSCRIPT_END_TOLERANCE) {
        setTranscriptFollowing(true);
        requestTranscriptEnd();
      }
    };
    const wheelIntent = (event: WheelEvent) => {
      if (!event.deltaY || event.ctrlKey || event.metaKey || !transcriptReceivesWheel(event.target, scroller, event.deltaY)) return;
      const delta = transcriptWheelPixels(event.deltaY, event.deltaMode, parseFloat(getComputedStyle(scroller).lineHeight) || 16, scroller.clientHeight);
      userTranscriptScroll(delta < 0 ? "backward" : "forward");
      // This listener is deliberately non-passive (without cancelling the
      // event): it records the requested endpoint before compositor scrolling.
      // New streamed content may already exist when the later scroll arrives.
      if (transcriptInputTargetsEnd(scroller.scrollTop, scroller.scrollHeight, scroller.clientHeight, delta)) {
        setTranscriptFollowing(true);
        requestTranscriptEnd();
      }
    };
    const touchStarted = (event: TouchEvent) => {
      transcriptTouchY.current = event.touches.length === 1 ? event.touches[0].clientY : null;
      if (event.touches.length !== 1) transcriptIntent.current.endUserScroll(true);
    };
    const touchMoved = (event: TouchEvent) => {
      if (event.touches.length !== 1) {
        transcriptTouchY.current = null;
        transcriptIntent.current.endUserScroll(true);
        return;
      }
      const y = event.touches[0].clientY;
      const previous = transcriptTouchY.current;
      transcriptTouchY.current = y;
      if (previous === null || previous === y) return;
      const delta = previous - y;
      if (!transcriptReceivesWheel(event.target, scroller, delta)) return;
      userTranscriptScroll(delta < 0 ? "backward" : "forward");
      if (transcriptInputTargetsEnd(scroller.scrollTop, scroller.scrollHeight, scroller.clientHeight, delta)) {
        setTranscriptFollowing(true);
        requestTranscriptEnd();
      }
    };
    const touchEnded = () => {transcriptTouchY.current = null;};
    const touchCancelled = () => {
      transcriptTouchY.current = null;
      transcriptIntent.current.endUserScroll(true);
    };
    const scrollEnded = () => transcriptIntent.current.endUserScroll();
    let scrollEndTimer: number | undefined;
    const idleScrollEnd = () => {
      clearTimeout(scrollEndTimer);
      scrollEndTimer = window.setTimeout(scrollEnded, 150);
    };
    scroller.addEventListener("hstudio-scroll-intent", scrollIntent);
    scroller.addEventListener("wheel", wheelIntent, {capture: true, passive: false});
    scroller.addEventListener("touchstart", touchStarted, {capture: true, passive: false});
    scroller.addEventListener("touchmove", touchMoved, {capture: true, passive: false});
    scroller.addEventListener("touchend", touchEnded, {capture: true, passive: false});
    scroller.addEventListener("touchcancel", touchCancelled, {capture: true, passive: false});
    scroller.addEventListener("scrollend", scrollEnded);
    // Older WebKit versions lack scrollend. Match the virtualizer's standard
    // scroll-idle interval rather than retaining an old forward gesture.
    if (!Reflect.has(scroller, "onscrollend")) scroller.addEventListener("scroll", idleScrollEnd, {passive: true});
    return () => {
      observer.disconnect();
      scroller.removeEventListener("hstudio-scroll-intent", scrollIntent);
      scroller.removeEventListener("wheel", wheelIntent, true);
      scroller.removeEventListener("touchstart", touchStarted, true);
      scroller.removeEventListener("touchmove", touchMoved, true);
      scroller.removeEventListener("touchend", touchEnded, true);
      scroller.removeEventListener("touchcancel", touchCancelled, true);
      scroller.removeEventListener("scrollend", scrollEnded);
      scroller.removeEventListener("scroll", idleScrollEnd);
      clearTimeout(scrollEndTimer);
    };
  }, [session?.id, requestTranscriptEnd, userTranscriptScroll, setTranscriptFollowing]);
  useEffect(() => {
    if (session?.id && !remote) messageInput.current?.focus({preventScroll: true});
  }, [session?.id, remote]);
  useEffect(() => {
    const input = messageInput.current;
    if (!input) return;
    input.style.height = "auto";
    input.style.height = `${Math.min(180, input.scrollHeight)}px`;
  }, [text, session?.id]);
  useLayoutEffect(() => {
    if (transcriptIntent.current.following) requestTranscriptEnd();
  }, [session?.messages, approval, requestTranscriptEnd]);

  const copyMessage = useCallback(
    (value: string) => {
      void copyText(value).then(() => onNotify("Copied")).catch((error) => onNotify(errorText(error), true));
    },
    [onNotify]
  );

  const operation = async (work: () => Promise<void>) => {
    if (gate.current) return false;
    gate.current = true;
    setBusy(true);
    setError(null);
    try {
      await work();
      return true;
    } catch (error) {
      report(error);
      return false;
    } finally {
      gate.current = false;
      setBusy(false);
    }
  };
  const create = () => {
    if (busy || !draftTemplate.current) return;
    draftMode.current = preferDraft = true;
    if (draftSession.current) drafts.current.set(draftSession.current, textRef.current);
    drafts.current.delete(NEW_CHAT_KEY);
    saveAttachments(NEW_CHAT_KEY, []);
    draftSession.current = NEW_CHAT_KEY;
    const selection = session || initialChatSelection(draftTemplate.current, profiles,
      imageOptions.map(item => item.profile), externalModels[0]?.id);
    setPendingChat({
      ...draftTemplate.current,
      profileAlias: selection.profileAlias,
      profileId: selection.externalModelId ? null : selection.profileId || null,
      externalModelId: selection.externalModelId || null,
    });
    setSelected(null);
    initialSessionPublished.current = true;
    onNavigateSession?.(null);
    setSession(null);
    setText("");
    textRef.current = "";
    setSendError(null);
    if (!remote) requestAnimationFrame(() => messageInput.current?.focus({preventScroll: true}));
  };
  useImperativeHandle(remoteControlsRef, () => ({newChat: create}));
  const handledChatRequest = useRef<number | null>(null);
  useEffect(() => {
    if (!newChatRequest || handledChatRequest.current === newChatRequest.id || remote || !native || !loaded || busy || !draftTemplate.current) return;
    handledChatRequest.current = newChatRequest.id;
    create();
    drafts.current.set(NEW_CHAT_KEY, newChatRequest.text);
    textRef.current = newChatRequest.text;
    setText(newChatRequest.text);
    onNewChatRequestHandled?.(newChatRequest.id);
    requestAnimationFrame(() => {
      messageInput.current?.focus({preventScroll: true});
      messageInput.current?.setSelectionRange(newChatRequest.text.length, newChatRequest.text.length);
    });
  }, [newChatRequest, remote, native, loaded, busy, pendingChat, onNewChatRequestHandled]);
  const remoteTitle = selected ? session?.title || "Opening chat…" : "New chat";
  const remoteProject = session?.projectName || (session?.projectDirectory ? sessionLabel(session) : "");
  const canCreateRemote = native && !busy && loaded && !!draftTemplate.current;
  useEffect(() => {
    onRemoteViewChange?.({title: remoteTitle, project: remoteProject, canCreate: canCreateRemote});
  }, [remoteTitle, remoteProject, canCreateRemote, onRemoteViewChange]);
  const configure = (
    patch: Partial<AgentConfig>,
    alias = session?.profileAlias,
    projectDirectory?: string,
    externalModelId: string | null = session?.externalModelId || null,
    profileId: string | null = session?.profileId || null,
  ) => {
    if (!session || isWorking) return Promise.resolve(false);
    const id = session.id;
    const selectedProfileId = externalModelId ? null : profileId;
    const local = resolveChatConfiguration({profileAlias:alias || "", profileId:selectedProfileId, externalModelId},
      settings.modelProfiles, imageProfiles);
    const levels = externalModelId
      ? externalModels.find((item) => item.id === externalModelId)
          ?.reasoningEffortLevels
      : local.profile ? configurationModel(local.profile, library)?.capabilities?.reasoningEffortLevels : undefined;
    return operation(async () => {
      const config = {
        ...session.config,
        ...patch,
        reasoningEffort: supportedReasoningEffort(levels,
          patch.reasoningEffort === undefined ? session.config.reasoningEffort : patch.reasoningEffort),
      };
      if (!selected) {
        setPendingChat({...session, profileAlias: alias || "", profileId:selectedProfileId, externalModelId,
          config, projectDirectory: projectDirectory ?? session.projectDirectory});
        return;
      }
      const saved = await api.agentConfigure(
        id,
        alias || "",
        config,
        projectDirectory,
        externalModelId,
        selectedProfileId,
      );
      verifyPermissionChange(saved, patch.permissionMode);
      if ((saved.externalModelId || null) !== externalModelId ||
        (selectedProfileId && saved.profileId !== selectedProfileId))
        throw Error(
          "The desktop process did not apply the model selection. Rebuild and restart hStudio."
        );
      if (selectedRef.current === id) setSession(saved);
      await refreshSession(id);
    });
  };
  /** Put the chat's own draft back in the composer. */
  const stopEditing = () => {
    if (editing) saveAttachments(attachmentKey, []);
    draftSession.current = selectedRef.current || NEW_CHAT_KEY;
    textRef.current = drafts.current.get(draftSession.current) || "";
    setText(textRef.current);
    setEditing(null);
  };
  const send = (regenerate?: AgentMessage) => {
    if (!session || !loaded || !(regenerate || hasMessage) || isWorking || busy || !canInfer) return;
    const submitted = regenerate ? regenerate.content : text;
    setTranscriptFollowing(true);
    setSendError(null);
    void operation(async () => {
      let target: AgentSession = session;
      try {
        const uploads = regenerate ? [] : await Promise.all(attachments.map(attachmentUpload));
        if (!selected) {
          target = await api.agentCreate(session.projectDirectory, session.profileAlias, session.externalModelId || null, session.profileId || null);
          drafts.current.set(target.id, submitted);
          if (attachments.length) {
            saveAttachments(target.id, attachments);
            saveAttachments(NEW_CHAT_KEY, []);
          }
          draftMode.current = preferDraft = false;
          selectedRef.current = target.id;
          setSelected(target.id);
          initialSessionPublished.current = true;
          onNavigateSession?.(target.id);
          setSession(target);
          setSessions(current => [target, ...current.filter(item => item.id !== target.id)]);
          target = await api.agentConfigure(target.id, session.profileAlias, session.config,
            session.projectDirectory, session.externalModelId || null, session.profileId || null);
          if (selectedRef.current === target.id) setSession(target);
        }
        await api.agentSend(target.id, submitted, uploads.length ? uploads : undefined, regenerate?.id || editing || undefined);
        if (!selected && draftTemplate.current) setPendingChat(draftTemplate.current);
        if (!regenerate) {
          saveAttachments(editing ? attachmentKey : target.id, []);
          if (!editing) drafts.current.set(target.id, "");
          drafts.current.delete(NEW_CHAT_KEY);
        }
        if (selectedRef.current === target.id) {
          if (!regenerate) stopEditing();
          setApproval(null);
          setWorkingLabel("Working");
        }
        await refreshSession(target.id, false);
        await refreshList();
      } catch (error) {
        if (selectedRef.current === target.id || !selectedRef.current) setSendError(errorText(error));
        throw error;
      }
    });
  };
  const replaceTurn = useRef<(message: AgentMessage, edit: boolean) => void>(() => {});
  replaceTurn.current = (message, edit) => {
    if (!edit) { send(message); return; }
    if (!selected) return;
    drafts.current.set(selected, text);
    draftSession.current = null;
    saveAttachments(`${selected}:edit`, []);
    setEditing(message.id);
    setText(message.content);
    messageInput.current?.focus({preventScroll: true});
  };
  // Typing re-renders this page; a stable callback spares the latest turn.
  const onReplace = useCallback((message: AgentMessage, edit: boolean) => replaceTurn.current(message, edit), []);
  const assignProject = (item: AgentSession, projectId: string | null) => {
    if (busy || agentIsWorking(item.status)) return;
    void operation(async () => {
      const saved = await api.agentSetProject(item.id, projectId);
      setSessions(items => items.map(chat => chat.id === saved.id ? saved : chat));
      if (selectedRef.current === saved.id) setSession(saved);
      if (projectId) {
        PROJECT_EXPANSION.set(projectId, true);
        setExpandedProjects(current => ({...current, [projectId]: true}));
        SIDEBAR_GROUP_EXPANSION.set("projects", true); setProjectsExpanded(true);
      }
      await refreshList();
    });
  };
  const projectDrag = useChatProjectDrag({enabled: native && !remote && !busy, contextKey: selected,
    onDrop: (chatId, projectId) => {
      const chat = sessions.find(item => item.id === chatId);
      if (chat && chat.projectId !== projectId) assignProject(chat, projectId);
    }});
  const searchQuery = chatQuery.trim().toLocaleLowerCase();
  const matchingChats = searchQuery ? sessions.filter(chat => `${chat.title} ${chat.projectName ?? ""}`.toLocaleLowerCase().includes(searchQuery)) : sessions;
  const matchingProjects = searchQuery ? projects.filter(project => project.name.toLocaleLowerCase().includes(searchQuery) || matchingChats.some(chat => chat.projectId === project.id)) : projects;
  const chatActions = (item: AgentSession): ActionMenuItem[] => [
    { id: "rename", label: "Rename", icon: "edit", disabled: busy, action: () => { setRenameChat(item); setRenameTitle(item.title); } },
    { id: "project", label: "Project", icon: "folder", disabled: busy || agentIsWorking(item.status), items: [
      ...projects.filter(project => project.id !== item.projectId).map(project => ({id: `project:${project.id}`, label: project.name, icon: "folder" as const, action: () => assignProject(item, project.id)})),
      ...(item.projectId ? [{id: "project:remove", label: `Remove from ${item.projectName || projects.find(project => project.id === item.projectId)?.name || "project"}`, icon: "close" as const, separatorBefore: true, action: () => assignProject(item, null)}] : []),
      ...(!projects.length ? [{id: "project:none", label: "No projects", disabled: true}] : []),
    ] },
    { id: "delete", label: "Delete chat", icon: "trash", danger: true, disabled: busy || agentIsWorking(item.status), action: () => setDeleteChat(item) },
  ];
  const projectActions = (project: AgentProject): ActionMenuItem[] => {
    const active = sessions.some(chat => chat.projectId === project.id && agentIsWorking(chat.status));
    return [
      {id: "edit", label: "Edit project", icon: "edit", disabled: busy || active || remote, reason: remote ? `Manage projects on ${remoteDeviceName || deviceName || "the host computer"}.` : active ? "Stop this project’s current turns before editing it." : undefined, action: () => setProjectEditor(project)},
      {id: "delete", label: "Delete project", icon: "trash", danger: true, disabled: busy || active || remote, reason: remote ? `Manage projects on ${remoteDeviceName || deviceName || "the host computer"}.` : active ? "Stop this project’s current turns before deleting it." : undefined, action: () => setDeleteProject(project)},
    ];
  };
  const showChatContext = (item: AgentSession, x: number, y: number) => {
    setChatMenu(null);
    void showNativeActionMenu(chatActions(item), {x, y}).then(opened => {
      if (!opened) setChatMenu({id: item.id, x, y});
    }).catch(error => onNotify(errorText(error), true));
  };
  const showProjectContext = (project: AgentProject, x: number, y: number) => {
    setProjectMenu(null);
    void showNativeActionMenu(projectActions(project), {x, y}).then(opened => {
      if (!opened) setProjectMenu({id: project.id, x, y});
    }).catch(error => onNotify(errorText(error), true));
  };
  const chatButton = (item: AgentSession, place: string) => (
    <div key={`${place}:${item.id}`} className={`agent-session-row${selected === item.id ? " selected" : ""}${remote ? " is-remote" : ""}${chatMenu?.id === item.id ? " menu-open" : ""}${projectDrag.draggedId === item.id ? " is-dragging" : ""}`}
      draggable={remote && !busy && !agentIsWorking(item.status)}
      onDragStart={event => { event.dataTransfer.setData("application/x-hstudio-chat", item.id); event.dataTransfer.effectAllowed = "move"; setDraggedChat(item.id); }}
      onDragEnd={() => { setDraggedChat(null); setDropProject(null); }}
      onContextMenu={event => { event.preventDefault(); event.stopPropagation(); showChatContext(item, event.clientX, event.clientY); }}>
      <button className={`agent-session-item${selected === item.id ? " selected" : ""}`}
        onPointerDown={event => { if (!agentIsWorking(item.status)) projectDrag.start(event, item.id, item.title); }}
        onClick={event => { if (projectDrag.consumeClick(event)) { event.preventDefault(); return; } draftMode.current = preferDraft = false; setSelected(item.id); initialSessionPublished.current = true; onNavigateSession?.(item.id); }}
        onKeyDown={event => { if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) { event.preventDefault(); const rect = event.currentTarget.getBoundingClientRect(); showChatContext(item, rect.left + 12, rect.bottom); } }}
        aria-current={selected === item.id ? "page" : undefined}>
        <span className="agent-session-title"><SidebarTitle title={item.title}/><ActivityIndicator state={agentIsWorking(item.status) ? "working" : chatIndicators[item.id]} /></span>
      </button>
      <button type="button" className="agent-sidebar-more icon-control" aria-label={`Actions for ${item.title}`} aria-haspopup="menu" aria-expanded={chatMenu?.id === item.id}
        onClick={event => { event.stopPropagation(); event.currentTarget.focus({preventScroll: true}); const trigger = event.currentTarget; const bounds = trigger.getBoundingClientRect(); setChatMenu(current => current?.id === item.id && current.trigger === trigger ? null : {id: item.id, x: bounds.right, y: bounds.bottom, trigger}); }}><Icon name="dots"/></button>
    </div>
  );

  const referenceTargets = useMemo<ChatReferenceTarget[]>(() => [
    ...profiles.map(profile => ({href: chatReferenceHref("model", profile.id), label: profile.name || profile.apiAlias, icon: "model" as const})),
    ...imageProfiles.map(profile => ({href: chatReferenceHref("model", profile.id), label: profile.name || profile.apiAlias, icon: "imageGeneration" as const})),
    ...library.filter(model => !profiles.some(profile => profile.modelPath === model.path)).map(model => ({href: chatReferenceHref("model", model.id), label: model.name, icon: "model" as const})),
    ...externalModels.map(model => ({href: chatReferenceHref("model", `external:${model.id}`), label: model.displayName || model.modelId, icon: "model" as const})),
    ...sessions.map(chat => ({href: chatReferenceHref("chat", chat.id), label: chat.title, icon: "message" as const})),
    ...projects.map(project => ({href: chatReferenceHref("project", project.id), label: project.name, icon: "folder" as const})),
  ], [profiles, imageProfiles, library, externalModels, sessions, projects]);
  const openChatReference = useCallback((destination: ChatReferenceDestination) => {
    if (remote) return false;
    if (destination.kind === "chat") {
      const chat = sessions.find(item => item.id === destination.id);
      if (!chat) return false;
      draftMode.current = preferDraft = false;
      setSelected(chat.id); initialSessionPublished.current = true; onNavigateSession?.(chat.id);
      return true;
    }
    if (destination.kind === "project") {
      const project = projects.find(item => item.id === destination.id);
      if (!project) return false;
      if (busy || sessions.some(chat => chat.projectId === project.id && agentIsWorking(chat.status))) {
        onNotify("Stop this project’s current turns before editing it.", true);
        return true;
      }
      setProjectEditor(project);
      return true;
    }
    if (destination.kind === "model" && destination.id.startsWith("external:")) {
      const model = externalModels.find(item => item.id === destination.id.slice("external:".length));
      if (!model) return false;
      if (busy || isWorking) {onNotify("Wait for this conversation’s current turn to finish before editing its model.", true); return true;}
      setEditingModel(model); setModelDialogOpen(true);
      return true;
    }
    return onOpenChatReference ? onOpenChatReference(destination) : false;
  }, [remote, sessions, projects, externalModels, onNavigateSession, onOpenChatReference, busy, isWorking, onNotify]);

  if (storageIssue) return <div className="agent-unavailable" role="status">
    <div><BrandMark/><h2>{storageIssue.title}</h2><p>{storageIssue.message}</p>
      {storageIssue.guideUrl && <a href={storageIssue.guideUrl} target="_blank" rel="noopener noreferrer">Read the access guide</a>}
    </div>
  </div>;
  return (
    <ChatReferenceProvider targets={referenceTargets} sessionId={selected || undefined} remote={remote} enabled={native} onOpen={openChatReference} onNotify={onNotify}>
    <div className="agent-page">
      <ChatDragPreview preview={projectDrag.preview} previewRef={projectDrag.previewRef}/>
      {
        <div className={`agent-workspace ${sidebarOpen ? "with-sidebar" : ""}`}>
            <aside
              className={`agent-sessions section-sidebar workspace-sidebar${sidebarOpen ? "" : " is-collapsed"}`}
              aria-hidden={!sidebarOpen}
              inert={!sidebarOpen}
              id="agent-session-sidebar"
              aria-label="hChat"
            >
              <div className="section-sidebar-inner">
              <div className="agent-sidebar-header">
              <SidebarSearchHeader title="hChat" placeholder="Search chats..." query={chatQuery} onQueryChange={setChatQuery}/>
              <Button icon="compose" disabled={!native || busy || !loaded || !draftTemplate.current}
                disabledReason={!native ? "Open the desktop app to chat." : "Wait for the current action."} onClick={create}>New chat</Button>
              </div>
              <div className="agent-sidebar-scroll">
              {!loaded ? <p className="workspace-empty">Loading chats…</p> : <nav aria-label="hChat conversations">
                <Disclosure className="agent-sidebar-section" summary="Projects" open={searchQuery ? true : projectsExpanded} onOpenChange={expanded => { SIDEBAR_GROUP_EXPANSION.set("projects", expanded); setProjectsExpanded(expanded); }}>
                  {matchingProjects.map(project => <div key={project.id} data-chat-project-id={project.id} data-drop-disabled={busy || undefined}
                    className={`agent-project-wrap${(projectDrag.targetId ?? dropProject) === project.id ? " is-drop-target" : ""}${remote ? " is-remote" : ""}${projectMenu?.id === project.id ? " menu-open" : ""}`}
                    onContextMenu={event => { event.preventDefault(); showProjectContext(project, event.clientX, event.clientY); }}
                    onDragOver={event => { if (!busy && event.dataTransfer.types.includes("application/x-hstudio-chat")) { event.preventDefault(); event.dataTransfer.dropEffect = "move"; setDropProject(project.id); } }}
                    onDragLeave={event => { if (!event.currentTarget.contains(event.relatedTarget as Node)) setDropProject(null); }}
                    onDrop={event => { const id = event.dataTransfer.getData("application/x-hstudio-chat") || draggedChat; if (!id) return; event.preventDefault(); event.stopPropagation(); setDropProject(null); setDraggedChat(null); const chat = sessions.find(item => item.id === id); if (chat && chat.projectId !== project.id) assignProject(chat, project.id); }}>
                    <Disclosure className="agent-project-group" summary={<><Icon name={(searchQuery || (expandedProjects[project.id] ?? true)) ? "folderOpen" : "folder"}/><SidebarTitle title={project.name}/></>}
                      open={searchQuery ? true : expandedProjects[project.id] ?? true}
                      onOpenChange={expanded => { PROJECT_EXPANSION.set(project.id, expanded); setExpandedProjects(current => ({...current, [project.id]: expanded})); }}
                      headerActions={<button type="button" className="agent-sidebar-more icon-control" aria-label={`Actions for project ${project.name}`} aria-haspopup="menu" aria-expanded={projectMenu?.id === project.id}
                        onClick={event => { event.stopPropagation(); event.currentTarget.focus({preventScroll: true}); const trigger = event.currentTarget; const bounds = trigger.getBoundingClientRect(); setProjectMenu(current => current?.id === project.id && current.trigger === trigger ? null : {id: project.id, x: bounds.right, y: bounds.bottom, trigger}); }}><Icon name="dots"/></button>}>
                      <div className="agent-project-chats">{matchingChats.filter(chat => chat.projectId === project.id).map(chat => chatButton(chat, project.id))}</div>
                    </Disclosure>
                  </div>)}
                  {!remote && <Button icon="plus" disabled={!native || busy || !loaded} onClick={() => setProjectEditor("new")}>Create project</Button>}
                </Disclosure>
                <Disclosure className="agent-sidebar-section" summary="Recents" open={searchQuery ? true : recentsExpanded} onOpenChange={expanded => { SIDEBAR_GROUP_EXPANSION.set("recents", expanded); setRecentsExpanded(expanded); }}>
                  {matchingChats.map(chat => chatButton(chat, "recent"))}
                  {!matchingChats.length && <p className="workspace-empty">{searchQuery ? "No matching chats" : "Your conversations will appear here."}</p>}
                </Disclosure>
              </nav>}
              </div>
              </div>
            </aside>
          <section className="agent-main agent-file-drop-zone" aria-label="hChat conversation" ref={fileDropHost}
            onDragEnter={event => { if (!event.dataTransfer.types.includes("Files")) return; event.preventDefault(); fileDragDepth.current++; if (native && !busy && !isWorking) setFileDragOver(true); }}
            onDragOver={event => { if (!event.dataTransfer.types.includes("Files")) return; event.preventDefault(); event.dataTransfer.dropEffect = native && !busy && !isWorking ? "copy" : "none"; }}
            onDragLeave={event => { if (!event.dataTransfer.types.includes("Files")) return; fileDragDepth.current = Math.max(0, fileDragDepth.current - 1); if (!fileDragDepth.current) setFileDragOver(false); }}
            onDrop={event => { if (!event.dataTransfer.types.includes("Files")) return; event.preventDefault(); event.stopPropagation(); fileDragDepth.current = 0; setFileDragOver(false); if (native && !busy && !isWorking) addAttachments(Array.from(event.dataTransfer.files)); }}>
            {fileDragOver && <div className="agent-file-drop-overlay" role="status"><span className="agent-file-drop-instruction surface-popover"><Icon name="attachment"/><strong>Drop to attach</strong></span></div>}
            {!session ? (
              selected ? (
                <Empty icon="message" title="Opening chat…" />
              ) : (
                <ChatWelcome />
              )
            ) : (
              <>
                <div className="agent-content">
                  <div className="agent-chat-column">
                    <div
                      className="agent-transcript"
                      ref={transcript}
                      onKeyDownCapture={event => {
                        const target = event.target as HTMLElement;
                        if (target.closest("input, textarea, select, [contenteditable='true']")) return;
                        if (event.key === " " && target.closest("button, a[href], [role='button'], [role='tab'], [role='menuitem']")) return;
                        const backward = ["ArrowUp", "PageUp", "Home"].includes(event.key) || (event.key === " " && event.shiftKey);
                        const forward = ["ArrowDown", "PageDown", "End", " "].includes(event.key);
                        if ((backward || forward) && !transcriptReceivesWheel(event.target, event.currentTarget, backward ? -1 : 1)) return;
                        if (["ArrowUp", "PageUp", "Home"].includes(event.key) || (event.key === " " && event.shiftKey))
                          userTranscriptScroll("backward");
                        else if (["ArrowDown", "PageDown", "End", " "].includes(event.key)) {
                          userTranscriptScroll("forward");
                          const node = event.currentTarget;
                          const delta = event.key === "End" || (event.key === "ArrowDown" && event.metaKey) ? Infinity : event.key === "ArrowDown" ?
                            (parseFloat(getComputedStyle(node).lineHeight) || 16) : node.clientHeight;
                          if (transcriptInputTargetsEnd(node.scrollTop, node.scrollHeight, node.clientHeight, delta)) {
                            setTranscriptFollowing(true);
                            requestTranscriptEnd();
                          }
                        }
                      }}
                      onScroll={(event) => {
                        const node = event.currentTarget;
                        const distance = node.scrollHeight - node.scrollTop - node.clientHeight;
                        const wasFollowing = transcriptIntent.current.following;
                        const following = transcriptIntent.current.observeScroll(distance);
                        if (!wasFollowing && following) requestTranscriptEnd();
                        if (session?.id) SESSION_SCROLL.set(session.id, {top: node.scrollTop, atBottom: following});
                        setShowScrollToBottom(distance > 160);
                      }}
                      aria-label="Conversation history"
                      role="log"
                      aria-live="off"
                    >
                      <div
                        className={`agent-transcript-content${
                          !session.messages.length && !sendError && !session.sendError && !session.lastError ? " is-empty" : ""
                        }`}
                      >
                        {!session.messages.length && !sendError && !session.sendError && !session.lastError && <ChatWelcome />}
                        <ChatTranscript
                          key={session.id}
                          session={session}
                          workingLabel={workingLabel}
                          activeWork={activeWork}
                          failure={sendError}
                          onCopy={copyMessage}
                          onReplace={native && canInfer && !usesImageModel && !editing ? onReplace : undefined}
                          scrollElementRef={transcript}
                          scrollControlRef={transcriptScroll}
                          scrollIntent={transcriptIntent.current}
                        >
                          <Presence show={!!approval}>
                          {approval && (
                            <section
                              className="agent-approval surface-card"
                              aria-label="Tool approval required"
                            >
                              <div className="agent-approval-heading">
                                <ToolIcon call={{id: approval.id, name: approval.toolName, arguments: JSON.stringify(approval.arguments), presentation: approval.presentation}} snapshots={session.toolIcons}/>
                                <strong>{toolEventLabel(JSON.stringify({name: approval.toolName, arguments: approval.arguments, presentation: approval.presentation}))}</strong>
                                <Badge tone="warning">Approval required</Badge>
                              </div>
                              {approval.explanation && (
                                <p>{approval.explanation}</p>
                              )}
                              <ApprovalContent approval={approval} />
                              <div className="agent-approval-actions">
                                <Button
                                  disabled={busy}
                                  onClick={() =>
                                    void operation(async () => {
                                      await api.agentApprove(
                                        session.id,
                                        approval.id,
                                        false
                                      );
                                      setApproval(null);
                                      setWorkingLabel("Working");
                                      await refreshSession(session.id, false);
                                    })
                                  }
                                >
                                  Deny
                                </Button>
                                <Button
                                  variant="primary"
                                  disabled={busy || remote && !!approval.desktopOnly}
                                  disabledReason={remote && approval.desktopOnly ? `Approve this installation in hStudio on ${remoteDeviceName || deviceName || "the host computer"}.` : undefined}
                                  onClick={() =>
                                    void operation(async () => {
                                      await api.agentApprove(
                                        session.id,
                                        approval.id,
                                        true
                                      );
                                      setApproval(null);
                                      setWorkingLabel("Working");
                                      await refreshSession(session.id, false);
                                    })
                                  }
                                >
                                  Allow once
                                </Button>
                              </div>
                            </section>
                          )}
                          </Presence>
                        </ChatTranscript>
                      </div>
                    </div>
                    <div className="agent-composer-wrap">
                      <button className={`agent-scroll-bottom icon-control${showScrollToBottom ? " is-visible" : ""}`}
                        aria-label="Scroll to latest message" aria-hidden={!showScrollToBottom}
                        tabIndex={showScrollToBottom ? 0 : -1} disabled={!showScrollToBottom}
                        onClick={scrollToLatest}>
                        {isWorking ? <>
                          <span className="agent-scroll-working"><Spinner label="Working" /></span>
                          <span className="agent-scroll-hover-arrow" aria-hidden="true"><Icon name="arrowDown" /></span>
                        </> : <Icon name="arrowDown" />}
                      </button>
                      <div className="agent-composer surface-card">
                        {showStartProvider && <div className="agent-composer-model-row">
                          <div className="agent-composer-runner">
                            <RunnerControls runner={runner || ({state: "stopped", active: false} as import("./lib/types").AppSnapshot["runner"])}
                              service={runnerService} models={runnerModels} remoteDeviceName={remoteDeviceName} native={native}
                              busy={runnerBusy} operation={runnerOperation} onRefresh={onRefreshRunner}
                              settings={remote ? undefined : settings} library={library} onNotify={onNotify}/>
                          </div>
                        </div>}
                        {editing && <div className="agent-composer-editing" role="status">
                          <Icon name="edit" /><span>Editing your last message. Sending it replaces the answer.</span>
                          <Button small icon="close" ariaLabel="Stop editing" title="Stop editing" onClick={() => { stopEditing(); messageInput.current?.focus({preventScroll: true}); }} />
                        </div>}
                        {attachments.length > 0 && <div className="agent-attachment-draft">
                          {attachments.map((file, index) => <ChatArtifact key={`${index}:${file.name}`} file={file} disabled={busy || isWorking}
                            onRemove={() => saveAttachments(attachmentKey, attachments.filter((_, i) => i !== index))}/>)}
                        </div>}
                        <textarea
                          ref={messageInput}
                          onPaste={event => {
                            if (!native || !event.clipboardData.files.length || busy || isWorking) return;
                            event.preventDefault();
                            addAttachments(Array.from(event.clipboardData.files));
                          }}
                          aria-label="Message the agent"
                          placeholder={
                            usesImageModel ? "Describe an image…" : session.projectId || session.projectDirectory
                              ? "Describe a task for this project…"
                              : "Message the model…"
                          }
                          value={text}
                          disabled={!native}
                          rows={1}
                          onChange={(event) => setText(event.target.value)}
                          onKeyDown={(event) => {
                            if (
                              event.key === "Enter" &&
                              !event.shiftKey &&
                              !event.nativeEvent.isComposing
                            ) {
                              event.preventDefault();
                              send();
                            }
                          }}
                        />
                        <div className="agent-composer-controls">
                          <div className="agent-composer-actions">
                            <input
                              type="file"
                              ref={fileInput}
                              hidden
                              multiple
                              onChange={(event) => {
                                const files = Array.from(event.target.files || []);
                                if (files.length) addAttachments(files);
                                event.target.value = "";
                              }}
                            />
                            <Button
                              small
                              icon="plus"
                              ariaLabel="Attach files"
                              title="Attach files"
                              disabled={busy || isWorking || pickingAttachments || !native || (usesImageModel && !imageModel?.supportsEdit)}
                              onClick={() => {
                                if (!isNative() || remote) { fileInput.current?.click(); return; }
                                setPickingAttachments(true);
                                void api.chatPickAttachments().then(receiveNativeAttachments).catch(error => onNotify(errorText(error), true)).finally(() => setPickingAttachments(false));
                              }}
                            />
                            <ChatModelPicker
                              internalLabel={remoteDeviceName || deviceName || "This device"}
                              options={[
                                ...profiles.map((item) => {
                                  const data = configurationModel(item, library);
                                  return {
                                    alias: configurationSelection(item.id),
                                    variant: !item.isDefault,
                                    label: profileLabel(item),
                                    source: "internal" as const,
                                    provider: "llama.cpp",
                                    contextSize: item.apiAlias === profile?.apiAlias ? context
                                      : residentContext(item.apiAlias) ?? resolveModelContext(item, settings.contextSize, data),
                                    autoContext: isAutoContext(item, settings.contextSize),
                                    capabilities: ["Text", ...(localImageInput(item.projectorPath) ? ["Image input"] : []),
                                      ...(data?.capabilities?.toolCalls === true ? ["Tools"] : [])],
                                    editDisabledReason: onEditInternalModel ? internalProfileEditBlockedReason
                                      : "Edit model settings in the desktop app.",
                                    efforts:
                                      data?.capabilities
                                        ?.reasoningEffortLevels || [],
                                    defaultEffort:
                                      item.reasoningEffort ||
                                      data?.capabilities
                                        ?.reasoningEffortDefault,
                                  };
                                }),
                                ...imageOptions.map(({profile: item, model}) => ({
                                  alias: configurationSelection(item.id),
                                  variant: !item.isDefault,
                                  label: profileLabel(item),
                                  source: "internal" as const,
                                  provider: "stable-diffusion.cpp",
                                  imageModel: true,
                                  defaultImageSize: item.imageSize ?? (model.width && model.height ? {width: model.width, height: model.height} : undefined),
                                  editDisabledReason: onEditInternalModel ? internalProfileEditBlockedReason
                                    : "Edit model settings in the desktop app.",
                                  capabilities: ["Image generation", ...(model.supportsEdit ? ["Image editing"] : [])],
                                  efforts: [],
                                })),
                                ...externalModels.map((item) => ({
                                  alias: `external:${item.id}`,
                                  label: item.displayName,
                                  source: "external" as const,
                                  provider: item.providerName,
                                  contextSize: item.id === externalModel?.id ? context : item.contextTokens,
                                  capabilities: ["Text", ...(item.metadata?.capabilities?.imageInput === true ? ["Image input"] : []),
                                    ...(item.metadata?.capabilities?.imageOutput === true ? ["Image output"] : []),
                                    ...(item.metadata?.capabilities?.toolCalls === true ? ["Tools"] : [])],
                                  efforts: item.reasoningEffortLevels || [],
                                  defaultEffort: item.metadata?.capabilities?.reasoningEffortDefault,
                                })),
                              ]}
                              value={
                                session.externalModelId
                                  ? `external:${session.externalModelId}`
                                  : session.profileId ? configurationSelection(session.profileId) : session.profileAlias
                              }
                              effort={session.config.reasoningEffort}
                              imageSize={usesImageModel ? session.config.imageSize : null}
                              disabled={busy || isWorking}
                              onAddModel={() => {
                                setEditingModel(null);
                                setModelDialogOpen(true);
                              }}
                              onSelect={(alias, effort, imageSize) => {
                                const external = externalModels.find(
                                  (item) => `external:${item.id}` === alias
                                );
                                const local = profiles.find(item => configurationSelection(item.id) === alias);
                                const image = imageOptions.find(item => configurationSelection(item.profile.id) === alias)?.profile;
                                void configure(
                                  { reasoningEffort: effort, imageSize: imageSize ?? null },
                                  external ? session.profileAlias : local?.apiAlias || (image ? IMAGE_PROFILE_PREFIX + image.apiAlias : ""),
                                  undefined,
                                  external?.id || null,
                                  local?.id || image?.id || null,
                                );
                              }}
                              onEditModel={(alias) => {
                                if (alias.startsWith("configuration:")) {
                                  onEditInternalModel?.(alias);
                                  return;
                                }
                                const model = externalModels.find(item => `external:${item.id}` === alias);
                                if (model) { setEditingModel(model); setModelDialogOpen(true); }
                              }}
                              onDownloadModel={onDiscover}
                            />
                            {!usesImageModel && <span className="agent-permission-select">
                              <Select
                                aria-label="Tool permissions"
                                className="chat-permission-trigger"
                                menuClassName="chat-permission-menu"
                                fitContent
                                optionIcons={{ask: "hand", fullAccess: "alert"}}
                                optionClassNames={{fullAccess: "is-full-access"}}
                                optionDescriptions={{
                                  ask: "Always ask to edit external files and use the internet",
                                  fullAccess:
                                    "Unrestricted access to the internet and any file on your computer",
                                }}
                                value={session.config.permissionMode || "ask"}
                                disabled={busy || isWorking}
                                onChange={(event) =>
                                  event.target.value === "fullAccess"
                                    ? (setError(null),
                                      setFullAccessConfirm(true))
                                    : configure({ permissionMode: "ask" })
                                }
                              >
                                <option value="ask">Ask for approval</option>
                                <option value="fullAccess">Full access</option>
                              </Select>
                            </span>}
                          </div>
                          {!usesImageModel && <ContextUsage
                            context={context}
                            autoContext={autoContext}
                            usage={session.usage}
                            estimatedTokens={estimate?.requestTokens}
                          />}
                          {isWorking ? (
                            <Button
                              small
                              icon="stop"
                              ariaLabel="Stop response"
                              title="Stop response"
                              disabled={busy}
                              onClick={() =>
                                void operation(async () => {
                                  await api.agentCancel(session.id);
                                  setApproval(null);
                                  setWorkingLabel("Stopping");
                                })
                              }
                            />
                          ) : (
                            <Button
                              small
                              variant="primary"
                              icon="arrowUp"
                              ariaLabel="Send message"
                              disabled={
                                busy || !loaded || !hasMessage || !native || !canInfer
                              }
                              disabledReason={
                                !usesExternal && !inferenceReady
                                  ? runnerBusy || runnerOperation === "starting" || runner?.state === "starting"
                                    ? "Wait for the provider to finish starting."
                                    : "Start the provider or select an external model"
                                  : usesImageModel ? imageSendBlock
                                  : !nativeToolsReady
                                  ? "Rebuild and restart the desktop app."
                                  : !modelAvailable
                                  ? session.profileId || session.profileAlias || session.externalModelId
                                    ? "The selected model is unavailable. Select another model."
                                    : "Select a model."
                                  : "Enter a message."
                              }
                              busy={busy}
                              onClick={() => send()}
                            />
                          )}
                        </div>
                      </div>
                    </div>
                  </div>

                </div>
              </>
            )}
          </section>
        </div>
      }
      {modelDialogOpen && (
        <AgentModelDialog
          initial={editingModel}
          initialEffort={session?.externalModelId === editingModel?.id ? session?.config.reasoningEffort : null}
          onRemove={async (id) => {
            await api.agentDeleteExternalModel(id);
            await refreshModels();
            if (session?.externalModelId === id)
              await configure({reasoningEffort: null}, profiles[0]?.apiAlias || "", undefined, null, profiles[0]?.id || null);
          }}
          onClose={() => {
            setModelDialogOpen(false);
            setEditingModel(null);
          }}
          onSave={async (input: AgentExternalModelInput, effort?: string | null) => {
            const saved = await api.agentSaveExternalModel(input);
            await refreshModels();
            if (session && !isWorking && (!editingModel || session.externalModelId === saved.id)) {
              const selected = await configure(
                { reasoningEffort: supportedReasoningEffort(saved.reasoningEffortLevels, effort === undefined && session.externalModelId === saved.id ? session.config.reasoningEffort : effort) },
                session.profileAlias,
                undefined,
                saved.id
              );
              if (!selected)
                onNotify(
                  "The connection was saved. Select its model from the menu to continue.",
                  true
                );
            }
            return saved;
          }}
        />
      )}
      {chatMenu && sessions.some(item => item.id === chatMenu.id) && <ChatSessionMenu x={chatMenu.x} y={chatMenu.y} trigger={chatMenu.trigger}
        items={chatActions(sessions.find(item => item.id === chatMenu.id)!)} onClose={() => setChatMenu(null)}/>}
      {projectMenu && projects.some(item => item.id === projectMenu.id) && <ActionMenu x={projectMenu.x} y={projectMenu.y} trigger={projectMenu.trigger}
        items={projectActions(projects.find(item => item.id === projectMenu.id)!)} label="Project actions" onClose={() => setProjectMenu(null)}/>}
      {!remote && projectEditor && <ProjectEditor project={projectEditor === "new" ? null : projectEditor} onClose={() => setProjectEditor(null)}
        onSave={saved => { setProjects(current => current.some(project => project.id === saved.id) ? current.map(project => project.id === saved.id ? saved : project) : [...current, saved]); setProjectEditor(null); void refreshList().catch(report); }}/>}
      {!remote && deleteProject && <Modal title={`Delete ${deleteProject.name}?`} onClose={() => { if (!busy) setDeleteProject(null); }}
        footer={<><Button disabled={busy} onClick={() => setDeleteProject(null)}>Cancel</Button><Button variant="danger" busy={busy} onClick={() => void operation(async () => {
          await api.agentDeleteProject(deleteProject.id); setDeleteProject(null); await refreshList(); if (selectedRef.current) await refreshSession(selectedRef.current);
        })}>Delete project</Button></>}>
        <p>This removes the local project. Its chats remain in Recents, and files on this computer are kept.</p>
      </Modal>}
      {renameChat && (
        <Modal
          title="Rename chat"
          onClose={() => {
            if (!busy) setRenameChat(null);
          }}
          footer={
            <>
              <Button disabled={busy} onClick={() => setRenameChat(null)}>
                Cancel
              </Button>
              <Button
                variant="primary"
                busy={busy}
                disabled={busy || !renameTitle.trim()}
                onClick={() =>
                  void operation(async () => {
                    const saved = await api.agentRename(
                      renameChat.id,
                      renameTitle.trim()
                    );
                    setSessions((items) =>
                      items.map((item) => (item.id === saved.id ? saved : item))
                    );
                    if (selectedRef.current === saved.id) setSession(saved);
                    setRenameChat(null);
                  })
                }
              >
                Save
              </Button>
            </>
          }
        >
          <Field label="Chat name">
            <input
              className="text-input"
              aria-label="Chat name"
              autoFocus
              maxLength={160}
              value={renameTitle}
              disabled={busy}
              onChange={(event) => setRenameTitle(event.target.value)}
            />
          </Field>
        </Modal>
      )}
      {fullAccessConfirm && session && (
        <Modal
          className="permission-dialog"
          title="Enable full access?"
          description="Run file, terminal and internet tools without approval in this chat."
          onClose={() => {
            if (!busy) setFullAccessConfirm(false);
          }}
          footer={
            <>
              <Button
                disabled={busy}
                onClick={() => setFullAccessConfirm(false)}
              >
                Cancel
              </Button>
              <Button
                variant="danger"
                busy={busy}
                disabled={isWorking}
                onClick={async () => {
                  if (await configure({ permissionMode: "fullAccess" }))
                    setFullAccessConfirm(false);
                }}
              >
                Enable full access
              </Button>
            </>
          }
        >
          <p>
            The agent can read and change files across this computer, execute
            commands and access the internet with your account’s OS permissions.
          </p>
          {error && <Notice tone="warning">{error}</Notice>}
        </Modal>
      )}
      {deleteChat && (
        <Modal
          title="Delete this chat?"
          description="Permanently delete this chat and its history. This cannot be undone."
          onClose={() => {
            if (!busy) setDeleteChat(null);
          }}
          footer={
            <>
              <Button disabled={busy} onClick={() => setDeleteChat(null)}>
                Cancel
              </Button>
              <Button
                variant="danger"
                busy={busy}
                disabled={agentIsWorking(deleteChat.status)}
                disabledReason="Stop this chat’s current turn before deleting it."
                onClick={() =>
                  void operation(async () => {
                    const id = deleteChat.id;
                    await api.agentDelete(id);
                    deletedChats.current.add(id);
                    ++listEpoch.current;
                    drafts.current.delete(id);
                    saveAttachments(id, []);
                    if (draftSession.current === id) {
                      draftSession.current = null;
                      textRef.current = "";
                      setText("");
                    }
                    if (selectedRef.current === id) {
                      draftMode.current = preferDraft = true;
                      selectedRef.current = null;
                      onNavigateSession?.(null);
                      ++refreshEpoch.current;
                      setSelected(null);
                      setSession(null);
                      setEstimate(null);
                      setApproval(null);
                    }
                    setDeleteChat(null);
                    setSessions((items) =>
                      items.filter((item) => item.id !== id)
                    );
                    await refreshList();
                  })
                }
              >
                Delete chat
              </Button>
            </>
          }
        >
          <p>{deleteChat.title}</p>
        </Modal>
      )}
    </div>
    </ChatReferenceProvider>
  );
}

export function ApprovalContent({ approval }: { approval: AgentApproval }) {
  const args =
    approval.arguments && typeof approval.arguments === "object"
      ? (approval.arguments as Record<string, unknown>)
      : {};
  if (approval.toolName === "attach_file" && typeof args.fileName === "string") {
    return <div className="agent-change-preview">
      <strong>{args.fileName}{typeof args.sizeBytes === "number" ? ` · ${bytes(args.sizeBytes)}` : ""}</strong>
      {typeof args.resolvedPath === "string" && <pre>{args.resolvedPath}</pre>}
    </div>;
  }
  if (typeof args.integrationId === "string") {
    const integration=args.integration && typeof args.integration === "object" ? args.integration as Record<string,unknown> : {};
    return <div className="agent-change-preview">
      <strong>{typeof args.toolName === "string" ? args.toolName : "Integration setup"}</strong>
      <span>{typeof integration.name === "string" ? integration.name : args.integrationId}</span>
      {typeof integration.endpoint === "string" ? <span>{integration.endpoint}</span> : null}
      {args.arguments && typeof args.arguments === "object" ? <pre>{JSON.stringify(args.arguments, null, 2)}</pre> : null}
    </div>;
  }
  if (typeof args.command === "string")
    return (
      <div className="agent-change-preview">
        {typeof args.workingDirectory === "string" && (
          <>
            <span>Working directory</span>
            <strong>{args.workingDirectory}</strong>
          </>
        )}
        <pre>{args.command}</pre>
      </div>
    );
  if (typeof args.path === "string" && typeof args.content === "string")
    return (
      <div className="agent-change-preview">
        <strong>{args.path}</strong>
        <span>
          {typeof args.expectedContent === "string"
            ? "Updated file content"
            : "New file content"}
        </span>
        <pre>{args.content}</pre>
      </div>
    );
  if (
    typeof args.path === "string" &&
    typeof args.oldText === "string" &&
    typeof args.newText === "string"
  )
    return (
      <div className="agent-change-preview">
        <strong>{args.path}</strong>
        <span>Replace this text</span>
        <pre>{args.oldText}</pre>
        <span>With</span>
        <pre>{args.newText}</pre>
      </div>
    );
  if (typeof args.url === "string") return <pre>{args.url}</pre>;
  if (typeof args.query === "string") return <pre>{args.query}</pre>;
  return <pre>{approvalPreview(approval)}</pre>;
}

function ChatWelcome() {
  return (
    <div className="agent-welcome">
      <BrandMark />
      <p>Send a message to start a conversation</p>
    </div>
  );
}
