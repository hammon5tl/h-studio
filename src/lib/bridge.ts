import { invoke } from "@tauri-apps/api/core";
import type {
  AppSnapshot,
  Settings,
  ScannedModel,
  HubSearchPage,
  HubFile,
  ModelMemoryMetadata,
  DownloadJob,
  RemoteAccessStatus,
  LanAccessStatus,
  RemoteHealthCheck,
  SystemServiceStatus,
} from "./types";
export const isNative = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
async function call<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  if (!isNative()) throw new Error("This operation requires the desktop app.");
  return invoke<T>(command, args);
}
export const api = {
  getSnapshot: () => call<AppSnapshot>("get_snapshot"),
  getSettings: () => call<Settings>("get_settings"),
  saveSettings: (settings: Settings) =>
    call<Settings>("save_settings", { settings }),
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
  startRunner: () => call<void>("start_runner"),
  stopRunner: () => call<void>("stop_runner"),
  searchModels: (query: string, cursor: string | null = null) =>
    call<HubSearchPage>("search_models", { query, cursor }),
  listRepositoryFiles: (repo: string) =>
    call<HubFile[]>("list_repository_files", { repo }),
  inspectRepositoryFile: (repo: string, file: string, revision: string) =>
    call<ModelMemoryMetadata>("inspect_repository_file", {
      repo,
      file,
      revision,
    }),
  startDownload: (repo: string, file: string, revision: string) =>
    call<DownloadJob>("start_download", { repo, file, revision }),
  resumeDownload: (id: string) => call<DownloadJob>("resume_download", { id }),
  cancelDownload: (id: string) => call<void>("cancel_download", { id }),
  getRemoteAccess: () => call<RemoteAccessStatus>("get_remote_access"),
  getLanAccess: () => call<LanAccessStatus>("get_lan_access"),
  checkRemoteAccess: (transport: "https" | "lan") =>
    call<RemoteHealthCheck>("check_remote_access", { transport }),
  revealRemoteKey: () => call<string>("reveal_remote_key"),
  rotateRemoteKey: () => call<string>("rotate_remote_key"),
  getSystemServiceStatus: () =>
    call<SystemServiceStatus>("system_service_status"),
  uninstallRunnerService: () =>
    call<SystemServiceStatus>("uninstall_runner_service"),
  installSystemService: (enabled: boolean) =>
    call<SystemServiceStatus>("install_system_service", { enabled }),
};
export const DEFAULT_SETTINGS: Settings = {
  apiPort: 8082,
  runnerPath: "",
  modelDirectories: [],
  downloadDirectory: "",
  runnerAutostart: false,
  appAutostart: false,
  startMinimized: false,
  closeToTray: true,
  contextSize: 32768,
  modelIdleTimeoutSeconds: 60,
  gpuLayers: "all",
  device: "",
  amdVulkanWorkaround: false,
  exposedModelPaths: [],
  modelProfiles: [],
  remoteAccess: {
    enabled: false,
    bindAddress: "0.0.0.0",
    port: 8443,
    advertisedHost: "",
    certificatePath: "",
    privateKeyPath: "",
  },
  lanAccess: {
    enabled: false,
    bindAddress: "0.0.0.0",
    port: 8083,
    advertisedHost: "",
  },
  runnerBeforeLogin: false,
};
