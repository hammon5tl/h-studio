import type { ImageSize } from "./imageProfiles";
import { workflowToolLabel } from "./toolPresentation";
export interface AgentConfig {
  systemPrompt: string;
  permissionMode: "ask" | "fullAccess";
  projectFiles: boolean;
  editFiles: boolean;
  shell: boolean;
  internet: boolean;
  skills: boolean;
  integrations: boolean;
  searxngUrl: string;
  reasoningEffort: string | null;
  imageSize?: ImageSize | null;
  skillDirectories: string[];
}
export type ChatSettings = Pick<AgentConfig, "systemPrompt" | "projectFiles" | "editFiles" | "shell" | "internet" | "skills" | "integrations" | "searxngUrl" | "skillDirectories">;
export interface AgentProject {
  id: string;
  name: string;
  directories: string[];
  sharedContext: boolean;
  createdAt: string;
  updatedAt: string;
}
export type AgentProjectInput = Pick<AgentProject, "name" | "directories" | "sharedContext"> & {id?: string};
export interface AgentToolPresentation {
  displayName: string;
  iconName?: string;
  iconKey?: string;
}
export interface AgentToolCall {
  id: string;
  name: string;
  arguments: string;
  presentation?: AgentToolPresentation;
}
export type ActiveWork = { kind: "reasoning" | "response" | "tool" | "idle"; callId?: string };
export interface ChatAttachment {
  id: string;
  fileName: string;
  mimeType: string;
  sizeBytes: number;
}
export interface ChatAttachmentUpload {
  fileName: string;
  dataBase64: string;
}
export interface AgentMessage {
  createdAtMs?: number;
  turnStartedAtMs?: number;
  turnDurationMs?: number;
  turnStatus?: string;
  turnError?: string;
  id: string;
  role: string;
  content: string;
  attachments?: ChatAttachment[];
  compactionStatus?: "running" | "completed" | "failed" | "cancelled";
  compactionTrigger?: {reason: string; contextTokens: number; thresholdTokens: number; inputTokens: number; outputTokens: number; estimated: boolean; finishReason?: string};
  generationFinishReason?: string;
  tokensPerSecond?: number;
  modelLoadStatus?: "loading" | "ready" | "failed" | "cancelled";
  modelLoadProgress?: number;
  modelLoadStage?: import("./modelLoadProgress").ModelLoadStage;
  promptProgress?: {status: "reading" | "completed" | "failed" | "cancelled"; total: number; cached: number; processed: number};
  reasoning?: string;
  toolName?: string;
  toolCallId?: string;
  toolCalls?: AgentToolCall[];
}
export interface AgentUsage {
  promptTokens: number;
  completionTokens: number;
  lastPromptTokens: number;
  requests: number;
  reportedRequests?: number;
  unreportedRequests?: number;
  lastUsageReported?: boolean;
  contextUsageCurrent?: boolean;
  currentContextTokens?: number;
  contextLimitTokens?: number;
  currentContextEstimated?: boolean;
  lastCompletionTokens?: number;
  reasoningTokens?: number;
  cachedPromptTokens?: number;
  lastRequestCompleted?: boolean;
}
export interface ImageGenerationProgress {
  width: number;
  height: number;
  percent: number;
  previewPng?: string;
  stage?: "loadingModel" | "encodingPrompt" | "generating" | "decoding";
  stagePercent?: number;
  loadingPart?: number;
}
export interface AgentSession {
  id: string;
  title: string;
  projectDirectory: string;
  projectId?: string | null;
  projectName?: string;
  projectDirectories?: string[];
  profileAlias: string;
  profileId?: string | null;
  externalModelId?: string | null;
  config: AgentConfig;
  messages: AgentMessage[];
  status: string;
  createdAt: string;
  updatedAt: string;
  usage: AgentUsage;
  lastError: string | null;
  sendError?: string | null;
  contextStart: number;
  contextSummary: string;
  toolIcons?: Record<string, string>;
  imageGeneration?: ImageGenerationProgress;
}
export interface AgentApproval {
  id: string;
  toolName: string;
  arguments: unknown;
  explanation: string;
  desktopOnly?: boolean;
  presentation?: AgentToolPresentation;
}
export interface AgentEvent {
  sessionId: string;
  runId: string;
  kind: string;
  text?: string;
  approval?: AgentApproval;
}
export interface AgentEstimate {
  contextTokens?: number | null;
  outputReserveTokens?: number | null;
  inputBudgetTokens?: number | null;
  coreTokens: number;
  toolTokens: number;
  skillIndexTokens: number;
  totalOverheadTokens: number;
  conversationTokens: number;
  method: string;
  exact?: boolean;
  requestTokens?: number;
  templateTokens?: number;
  tools: string[];
  featureTokens?: Partial<
    Record<
      "projectFiles" | "editFiles" | "shell" | "internet" | "skills" | "integrations",
      number
    >
  >;
}
export interface AgentSkill {
  id: string;
  name: string;
  description: string;
  source: string;
  estimatedLoadTokens: number;
}

export const agentIsWorking = (status?: string) =>
  status === "running" ||
  status === "approval" ||
  status === "awaiting_approval";

export function contextOccupancy(context: number | null, usage: AgentUsage, estimatedTokens?: number | null) {
  // Current request occupancy is supplied passively by the native stream. It
  // may be an estimate until the provider reports usage. Completed-request
  // totals already include cached input and reasoning; never add them again.
  const hasCurrentContext =
    usage.contextUsageCurrent !== false &&
    Number.isSafeInteger(usage.currentContextTokens) &&
    (usage.currentContextTokens ?? -1) >= 0;
  const hasReportedContext =
    usage.requests > 0 &&
    usage.lastUsageReported === true &&
    usage.contextUsageCurrent !== false &&
    Number.isSafeInteger(usage.lastPromptTokens) &&
    usage.lastPromptTokens >= 0 &&
    Number.isSafeInteger(usage.lastCompletionTokens) &&
    (usage.lastCompletionTokens ?? -1) >= 0;
  const hasEstimate = Number.isSafeInteger(estimatedTokens) && (estimatedTokens ?? -1) >= 0;
  const usesEstimate = !hasCurrentContext && !hasReportedContext && hasEstimate;
  const tokens = hasCurrentContext
    ? (usage.currentContextTokens as number)
    : hasReportedContext
    ? usage.lastPromptTokens + (usage.lastCompletionTokens as number)
    : hasEstimate ? estimatedTokens as number : null;
  return {
    tokens,
    estimated: usesEstimate || (hasCurrentContext && usage.currentContextEstimated !== false),
    fraction:
      tokens === null || context === null || context <= 0
        ? null
        : tokens / context,
  };
}

export function verifyPermissionChange(
  saved: AgentSession,
  mode?: AgentConfig["permissionMode"]
) {
  if (mode && saved.config.permissionMode !== mode)
    throw new Error(
      "The desktop process did not apply this permission mode. Rebuild and restart hStudio."
    );
}
export function toolEventLabel(text?: string): string {
  if (!text) return "Using a tool";
  try {
    const value: unknown = JSON.parse(text);
    if (
      value &&
      typeof value === "object" &&
      "name" in value &&
      typeof value.name === "string"
    ) {
      if (["load_skill","list_integration_tools","call_integration_tool","request_integration_setup","install_skill","import_skill","generate_image","search_skill_marketplace"].includes(value.name)) {
        const event = value as {id?: string; name: string; arguments?: unknown; presentation?: AgentToolPresentation};
        return workflowToolLabel({id:event.id || "",name:event.name,arguments:typeof event.arguments === "string" ? event.arguments : JSON.stringify(event.arguments || {}),presentation:event.presentation}, "working");
      }
      return humanTool(value.name);
    }
    return "Using a tool";
  } catch {
    return /^[a-zA-Z0-9_ -]{1,80}$/.test(text)
      ? humanTool(text)
      : "Using a tool";
  }
}
export function humanTool(name: string): string {
  return name
    .replace(/_/g, " ")
    .replace(/^./, (letter) => letter.toUpperCase());
}
export function safeExternalUrl(value: string): string | null {
  try {
    const url = new URL(value);
    return ["https:", "http:"].includes(url.protocol) &&
      !url.username &&
      !url.password
      ? url.href
      : null;
  } catch {
    return null;
  }
}
export function sessionLabel(
  session: Pick<AgentSession, "projectDirectory">
): string {
  return (
    session.projectDirectory.split(/[\\/]/).filter(Boolean).at(-1) ||
    "No project"
  );
}
export function approvalPreview(approval: AgentApproval): string {
  return JSON.stringify(approval.arguments, null, 2);
}

/** Credentials stay in the native provider store, never in chat history. */
export interface AgentExternalModel {
  id: string;
  providerId: string;
  providerName: string;
  baseUrl: string;
  modelId: string;
  displayName: string;
  contextTokens: number | null;
  reasoningEffortLevels: string[];
  hasApiKey: boolean;
  headerNames: string[];
  metadata?: {
    provider?: {id: string; protocolVersion: number; features: string[]} | null;
    contextTokens: number | null;
    modelContextTokens: number | null;
    capabilities: import("./types").ScannedModel["capabilities"];
    defaults: import("./types").ScannedModel["modelDefaults"];
    architecture: string | null;
    quantization: string | null;
    parameterCount: number | null;
  } | null;
}
export function isHStudioModel(model: AgentExternalModel | null | undefined): boolean {
  return model?.metadata?.provider?.id === "h-studio" && model.metadata.provider.protocolVersion === 1;
}
export interface AgentExternalModelInput {
  id?: string;
  providerId: string;
  providerName: string;
  baseUrl: string;
  apiKey?: string | null;
  headers?: Record<string, string>;
  modelId: string;
  displayName: string;
  contextTokens?: number | null;
  reasoningEffortLevels?: string[];
}
