import { AUTO_CONTEXT } from "./modelContext";
import type {AccelerationStatus} from "./acceleration";
import type { AgentSession, AgentConfig, AgentProject, AgentProjectInput, AgentApproval, AgentEstimate, AgentSkill, AgentExternalModel, AgentExternalModelInput, AgentEvent, ChatAttachmentUpload } from "./agent";
import type { RuntimeDeviceReport } from "./runtimeDevices";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { remoteChatCall, isRemoteChat } from "./remoteChatTransport";
import type {
  AppSnapshot,
  BootDiagnostics,
  Settings,
  ScannedModel,
  HubSearchPage,
  HubFile,
  ModelAuxiliaries,
  ProfileAuxiliaries,
  ModelHeaderInspection,
  DownloadJob,
  ImageDownloadOption,
  LanAccessStatus,
  SystemServiceStatus,
  RemoteChatStatus,
  RemoteChatPairing,
  NetworkApiKey, IssuedApiKey, ConnectionSetupStatus,
} from "./types";
export const isNative = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export interface NativeAttachmentFile { path: string; fileName: string; mimeType: string; dataBase64: string }
async function call<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  if (isRemoteChat()) return remoteChatCall<T>(command, args);
  if (!isNative()) throw new Error("This operation requires the desktop app.");
  return invoke<T>(command, args);
}
export async function listenAgentEvents(handler: (event: AgentEvent) => void): Promise<() => void> {
  if (!isRemoteChat()) return listen<AgentEvent>("agent-event", ({payload}) => handler(payload));
  const stream = new EventSource("/chat/events", {withCredentials: true});
  const receive = (event: MessageEvent) => {
    try { handler(JSON.parse(event.data) as AgentEvent); } catch { /* A reconnect fetches durable session state. */ }
  };
  stream.addEventListener("agent-event", receive as EventListener);
  stream.addEventListener("resync", () => window.dispatchEvent(new Event("h-studio-chat-resync")));
  stream.onopen = () => window.dispatchEvent(new Event("h-studio-chat-resync"));
  stream.onerror = () => window.dispatchEvent(new Event("h-studio-chat-stream-error"));
  return () => stream.close();
}
export const api = {
  imageGenerationSkillGet: () => call<import("./imageGenerationSkill").ImageGenerationSkillConfig>("image_generation_skill_get"),
  imageGenerationSkillSave: (config: import("./imageGenerationSkill").ImageGenerationSkillInput) => call<import("./imageGenerationSkill").ImageGenerationSkillConfig>("image_generation_skill_save", {config}),
  imageModelOptions: (repo: string) => call<ImageDownloadOption[]>("image_model_options", {repo}),
  startImageModelDownload: (repo: string, file: string, revision: string, id: string) =>
    call<DownloadJob>("start_image_model_download", {repo, file, revision, id}),
  removeImageModel: (id: string) => call<void>("remove_image_model", {id}),
  accelerationStatus: () => call<AccelerationStatus>("acceleration_status"),
  startAccelerationSetup: (candidateId: string) => call<AccelerationStatus>("start_acceleration_setup", {candidateId}),
  cancelAccelerationSetup: () => call<AccelerationStatus>("cancel_acceleration_setup"),
  accelerationPromptDismissed: () => call<boolean>("acceleration_prompt_dismissed"),
  setAccelerationPromptDismissed: (dismissed: boolean) => call<boolean>("set_acceleration_prompt_dismissed", {dismissed}),
  runtimeDevices: () => call<RuntimeDeviceReport>("runtime_devices"),
  integrationChooseIcon: () => call<string|null>("integration_choose_icon"),
  marketplacesChooseFile: () => call<string|null>("marketplaces_choose_file"),
  agentReadArtifact: (id:string) => call<{mimeType:string;dataBase64:string;fileName:string}>("agent_read_artifact",{id}),
  agentOpenReference: (sessionId: string, path: string) => call<import("./types").OpenChatReference>("agent_open_reference", {sessionId, path}),
  agentRevealReference: (sessionId: string, path: string) => call<void>("agent_reveal_reference", {sessionId, path}),
  agentSaveArtifact: (id: string) => call<boolean>("agent_save_artifact", {id}),
  agentRevealArtifact: (id: string) => call<void>("agent_reveal_artifact", {id}),
  chatPickAttachments: () => call<NativeAttachmentFile[]>("chat_pick_attachments"),
  chatReadAttachments: (paths: string[]) => call<NativeAttachmentFile[]>("chat_read_attachments", {paths}),
  chatRevealAttachment: (path: string) => call<void>("chat_reveal_attachment", {path}),
  integrationSkills: () => call<(AgentSkill & {removable:boolean})[]>("integration_skills"),
  integrationImportSkill: (path:string) => call<(AgentSkill & {removable:boolean})[]>("integration_import_skill", {path}),
  integrationDeleteSkill: (id:string) => call<void>("integration_delete_skill", {id}),
  integrationsAuthenticate: (id:string,clientId?:string) => call<{authorizationUrl:string}>("integrations_authenticate", {id,clientId}),
  integrationsSearchCatalog: (query:string,cursor:string|null=null) => call<import("./integrations").IntegrationCatalogPage>("integrations_search_catalog", {query,cursor}),
  integrationCatalogEntry: (id:string) => call<import("./integrations").IntegrationCatalogEntry>("integration_catalog_entry", {id}),
  integrationsList: () => call<import("./integrations").McpIntegration[]>("integrations_list"),
  integrationsSave: (integration: import("./integrations").McpIntegrationInput) => call<import("./integrations").McpIntegration>("integrations_save", {integration}),
  integrationsSaveCredentials: (credentials: import("./integrations").McpIntegrationCredentialsInput) => call<import("./integrations").McpIntegration>("integrations_save_credentials", {credentials}),
  integrationsCheck: (id: string) => call<import("./integrations").McpIntegration>("integrations_check", {id}),
  integrationsProbe: (id: string) => call<import("./integrations").McpIntegration>("integrations_check", {id, reconnect: false}),
  integrationsDelete: (id: string) => call<void>("integrations_delete", {id}),
  chatStorageAccess: () => call<BootDiagnostics>("chat_storage_access"),
  bootDiagnostics: () => call<BootDiagnostics>("boot_diagnostics"),
  resolveBootIssue: (id: string) => call<void>("resolve_boot_issue", {id}),
  chatRemoteStatus: () => call<RemoteChatStatus>("chat_remote_status"),
  setChatRemoteEnabled: (enabled: boolean) => call<RemoteChatStatus>("set_chat_remote_enabled", {enabled}),
  chatRemotePairing: (transport: "lan" | "tailscale" = "lan") => call<RemoteChatPairing>("chat_remote_pairing", {transport}),
  connectionSetupStatus: (sshHost = "", sshPort = 22) => call<ConnectionSetupStatus>("connection_setup_status", {sshHost, sshPort}),
  enableSshServer: (sshHost = "", sshPort = 22) => call<ConnectionSetupStatus>("enable_ssh_server", {sshHost, sshPort}),
  tailscaleSetupStatus: () => call<ConnectionSetupStatus>("tailscale_setup_status"),
  setupTailscale: () => call<ConnectionSetupStatus>("setup_tailscale"),
  listApiKeys: (scope: "lan") => call<NetworkApiKey[]>("list_api_keys", {scope}),
  issueApiKey: (scope: "lan", name: string, id: string | null = null) => call<IssuedApiKey>("issue_api_key", {scope,name,id}),
  revokeApiKey: (scope: "lan", id: string) => call<void>("revoke_api_key", {scope,id}),
  chatRemoteRevoke: (deviceId: string) => call<RemoteChatStatus>("chat_remote_revoke", {deviceId}),
  dismissRunnerError: (expected: string) => call<void>("dismiss_runner_error", {expected}),
  setPowerAccess: (enabled: boolean) => call<void>("set_power_access", {enabled}),
  agentSessions: () => call<AgentSession[]>("agent_sessions"),
  agentProjects: () => call<AgentProject[]>("agent_projects"),
  agentSaveProject: (project: AgentProjectInput) => call<AgentProject>("agent_save_project", {project}),
  agentDeleteProject: (id: string) => call<void>("agent_delete_project", {id}),
  agentSetProject: (sessionId: string, projectId: string | null) => call<AgentSession>("agent_set_project", {sessionId, projectId}),
  agentSession: (id: string, fromMessage?: string) => call<AgentSession>("agent_session", {id, fromMessage}),
  agentDraft: () => call<AgentSession>("agent_draft"),
  agentCreate: (projectDirectory: string, profileAlias: string, externalModelId: string | null = null, profileId: string | null = null) => call<AgentSession>("agent_create", {projectDirectory, profileAlias, externalModelId, profileId}),
  agentConfigure: (id: string, profileAlias: string, config: AgentConfig, projectDirectory?: string, externalModelId: string | null = null, profileId: string | null = null) => call<AgentSession>("agent_configure", {id, profileAlias, config, projectDirectory, externalModelId, profileId}),
  agentRename: (id: string, title: string) => call<AgentSession>("agent_rename", {id, title}),
  agentExternalModels: () => call<AgentExternalModel[]>("agent_external_models"),
  agentRefreshExternalModel: (id: string) => call<AgentExternalModel>("agent_refresh_external_model", {id}),
  agentSaveExternalModel: (model: AgentExternalModelInput) => call<AgentExternalModel>("agent_save_external_model", {model}),
  agentDeleteExternalModel: (id: string) => call<void>("agent_delete_external_model", {id}),
  getConnectionIdentity: () => call<{username: string | null}>("get_connection_identity"),
  agentDelete: (id: string) => call<void>("agent_delete", {id}),
  agentEstimate: (id: string | null, draft?: AgentSession) => call<AgentEstimate>("agent_estimate", {id, draft}),
  agentSkills: (id: string | null, draft?: AgentSession) => call<AgentSkill[]>("agent_skills", {id, draft}),
  agentPendingApproval: (id: string) => call<AgentApproval | null>("agent_pending_approval", {id}),
  /** `replace` is the id of the latest user message, whose turn makes way for this one. */
  agentSend: (id: string, text: string, attachments?: ChatAttachmentUpload[], replace?: string) => call<string>("agent_send", {id, text, attachments, replace}),
  agentCancel: (id: string) => call<void>("agent_cancel", {id}),
  agentApprove: (id: string, approvalId: string, allow: boolean) => call<void>("agent_approve", {id, approvalId, allow}),
  chooseAgentDirectory: () => call<string | null>("choose_agent_directory"),
  getSnapshot: () => call<AppSnapshot>("get_snapshot"),
  getSettings: () => call<Settings>("get_settings"),
  saveSettings: (settings: Settings, options?: {preserveModelConfigurations?: boolean; configurationId?: string}) =>
    call<Settings>("save_settings", { settings, ...options }),
  chooseDirectories: () => call<string[]>("choose_directories"),
  chooseGgufFile: () => call<string | null>("choose_gguf_file"),
  scanModels: () => call<ScannedModel[]>("scan_models"),
  deleteModel: (model: ScannedModel) =>
    call<{ settings: Settings; models: ScannedModel[]; warnings: string[] }>(
      "delete_model",
      {
        id: model.id,
        expectedSizeBytes: model.sizeBytes,
        expectedModifiedAt: model.modifiedAt,
      },
    ),
  providerModels: () => call<import("./providerControl").ProviderModels>("provider_models"),
  loadProviderModel: (alias:string) => call<void>("load_provider_model", {alias}),
  unloadProviderModel: (alias:string) => call<void>("unload_provider_model", {alias}),
  startRunner: () => call<void>("start_runner"),
  stopRunner: () => call<void>("stop_runner"),
  searchModels: (query: string, cursor: string | null = null, scope?: "chat" | "image") =>
    call<HubSearchPage>("search_models", { query, cursor, scope }),
  listRepositoryFiles: (repo: string) =>
    call<HubFile[]>("list_repository_files", { repo }),
  inspectRepositoryFile: (repo: string, file: string, revision: string) =>
    call<ModelHeaderInspection>("inspect_repository_file", {
      repo,
      file,
      revision,
    }),
  startDownload: (repo: string, file: string, revision: string) =>
    call<DownloadJob>("start_download", { repo, file, revision }),
  modelAuxiliaries: (repo: string, file: string, revision: string) =>
    call<ModelAuxiliaries>("model_auxiliaries", { repo, file, revision }),
  startModelDownload: (repo: string, file: string, revision: string, vision: string | null, acceleration: string | null) =>
    call<void>("start_model_download", { repo, file, revision, vision, acceleration }),
  profileAuxiliaries: (modelPath: string) =>
    call<ProfileAuxiliaries>("profile_auxiliaries", { modelPath }),
  resumeDownload: (id: string) => call<DownloadJob>("resume_download", { id }),
  cancelDownload: (id: string) => call<void>("cancel_download", { id }),
  removeDownload: (id: string, onProgress: (progress: {completedFiles: number; totalFiles: number}) => void) => {
    const progress = new Channel<{completedFiles: number; totalFiles: number}>();
    progress.onmessage = onProgress;
    return call<void>("remove_download", {id, progress});
  },
  getLanAccess: () => call<LanAccessStatus>("get_lan_access"),
  getSystemServiceStatus: () =>
    call<SystemServiceStatus>("system_service_status"),
  installSystemService: (enabled: boolean) =>
    call<SystemServiceStatus>("install_system_service", { enabled }),
};
export const DEFAULT_SETTINGS: Settings = {
  modelConfigurationSchema: 1,
  chat: {systemPrompt:"", projectFiles:true, editFiles:true, shell:true, internet:true, skills:true, integrations:true, searxngUrl:"", skillDirectories:[]},
  theme: "system",
  startPage: "overview",
  apiPort: 8082,
  runnerPath: "",
  modelDirectories: [],
  downloadDirectory: "",
  runnerAutostart: false,
  appAutostart: false,
  startMinimized: false,
  closeToTray: false,
  contextSize: AUTO_CONTEXT,
  maxLoadedModels: 2,
  modelIdleTimeoutSeconds: 60,
  memoryProtectionMode: "balanced",
  memoryReserveMib: 0,
  runnerMemoryLimitMib: 0,
  vramReserveMib: 0,
  runnerVramLimitMib: 0,
  gpuLayers: "auto",
  device: "",
  vulkanMemoryWorkaround: "auto",
  cudaLargerLaunchQueues: false,
  modelProfiles: [],
  lanAccess: {
    enabled: false,
    bindAddress: "0.0.0.0",
    port: 8083,
    advertisedHost: "",
  },
  remoteChat: {enabled: false, port: 8084},
  sshAccess: {enabled: false, port: 8085},
  runnerBeforeLogin: false,
};
