import { useState, type ReactNode } from "react";
import type {
  Settings,
  ScannedModel,
  RemoteAccessStatus,
  LanAccessStatus,
} from "./lib/types";
import {
  connectionConfig,
  outputBudget,
  profileContext,
  type ConnectionMode,
} from "./lib/connections";
import { Icon } from "./icons";
import {
  Badge,
  Button,
  Empty,
  LockedSection,
  Notice,
  PageHeading,
  Panel,
  Select,
} from "./ui";
import "./connections.css";
type Harness = "opencode" | "pi" | "deepseek" | "curl";
const origin = (scheme: string, host: string, port: number) =>
  `${scheme}://${
    host.includes(":") && !host.startsWith("[") ? `[${host}]` : host
  }:${port}`;
export function Connections({
  settings,
  library = [],
  remoteStatus,
  lanStatus,
  hostname,
  onCopy,
  onOpenSettings,
  onOpenLibrary,
}: {
  settings: Settings;
  library?: ScannedModel[];
  remoteStatus: RemoteAccessStatus | null;
  lanStatus?: LanAccessStatus | null;
  hostname?: string;
  onCopy: (text: string) => void;
  onOpenSettings: () => void;
  onOpenLibrary: () => void;
}) {
  const [harness, setHarness] = useState<Harness>("opencode");
  const [mode, setMode] = useState<ConnectionMode>("local");
  const [client, setClient] = useState<"desktop" | "terminal">("desktop");
  const [exampleAlias, setExampleAlias] = useState("");
  const remoteUrl =
    remoteStatus?.url ||
    (settings.remoteAccess.advertisedHost
      ? origin(
          "https",
          settings.remoteAccess.advertisedHost,
          settings.remoteAccess.port
        )
      : null);
  const lanHost =
    settings.lanAccess.advertisedHost ||
    (hostname ? `${hostname.replace(/\.local$/, "")}.local` : "");
  const lanUrl =
    lanStatus?.url ||
    (lanHost ? origin("http", lanHost, settings.lanAccess.port) : null);
  const config = connectionConfig(
    settings.apiPort,
    settings.modelProfiles,
    settings.contextSize,
    mode,
    remoteUrl,
    lanUrl,
    library
  );
  const profiles = config.profiles;
  const selected =
    profiles.find((p) => p.apiAlias === exampleAlias) || profiles[0];
  const alias = selected?.apiAlias || "";
  const authenticated = mode === "direct" || mode === "lan";
  const endpointLocked =
    mode === "direct"
      ? !settings.remoteAccess.enabled || !remoteUrl
      : mode === "lan"
      ? !settings.lanAccess.enabled || !lanUrl
      : false;
  const keyHelp = authenticated
    ? "Paste the actual API key copied from Llama Deck Settings → API credentials."
    : "Use local if this field is required; loopback and SSH do not require a key.";
  const selectedFields = (
    <>
      <CopyField label="Model ID" value={alias} onCopy={onCopy} />
      <CopyField
        label="Model display name"
        value={selected?.name || alias}
        onCopy={onCopy}
      />
    </>
  );
  return (
    <>
      <PageHeading
        title="Connections"
        description="Connect a coding client to the API profiles exposed by this runner."
      />
      <div className="connections-layout">
        <div className="stack">
          <Panel title="API endpoint" icon="plug">
            <div className="panel-body">
              <div
                className="tabs connection-modes"
                aria-label="Connection method"
              >
                {(
                  [
                    ["local", "This computer"],
                    ["lan", "Local network"],
                    ["ssh", "SSH tunnel"],
                    ["direct", "Remote HTTPS"],
                  ] as const
                ).map(([id, label]) => (
                  <button
                    key={id}
                    className={`tab ${mode === id ? "active" : ""}`}
                    onClick={() => setMode(id)}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <LockedSection
                locked={endpointLocked}
                title={
                  mode === "lan"
                    ? "Local network access is not enabled"
                    : "Remote HTTPS is not configured"
                }
                reason={
                  mode === "lan"
                    ? "Enable LAN inference in Settings and set the server address clients will use."
                    : "Enable HTTPS inference and configure the hostname or IP address clients will use."
                }
                action={<Button onClick={onOpenSettings}>Open Settings</Button>}
                className="connection-endpoint-content"
              >
                <CopyField
                  label="Base URL · include /v1"
                  value={config.api}
                  onCopy={onCopy}
                  prominent
                />
                {mode === "local" && (
                  <p className="form-help">
                    For clients running on this computer. A request loads the
                    selected API profile.
                  </p>
                )}
                {mode === "lan" && (
                  <>
                    {!lanStatus?.running && (
                      <Notice>
                        Start the runner to activate LAN inference.
                      </Notice>
                    )}
                    <p className="form-help">
                      Use this address from another device on the same network.
                      No SSH tunnel or router port forwarding is needed. The API
                      key is required.
                    </p>
                    <Notice>
                      LAN HTTP does not encrypt prompts or the key. Use it on a
                      trusted private network; choose HTTPS for encrypted
                      connections.
                    </Notice>
                  </>
                )}
                {mode === "ssh" && (
                  <>
                    <p className="section-caption">
                      On the client computer, open a terminal and replace the
                      SSH user and server address:
                    </p>
                    <Code
                      text={`ssh -N -L 18082:127.0.0.1:${settings.apiPort} user@linux-server.local`}
                      onCopy={onCopy}
                    />
                    <p className="form-help">
                      Keep that terminal open. Paste the Base URL above into
                      your client; it is the client-side end of the tunnel.
                    </p>
                  </>
                )}
                {mode === "direct" && (
                  <>
                    {!remoteStatus?.running && (
                      <Notice>
                        Start the runner to activate the HTTPS listener. Check
                        its health in Settings.
                      </Notice>
                    )}
                    <p className="form-help">
                      The hostname must match the certificate. Internet access
                      also needs a reachable public address and router
                      forwarding; a VPN is another option.
                    </p>
                    <details className="connection-details">
                      <summary>Trust the certificate on the client</summary>
                      <p className="form-help">
                        If Llama Deck generated the certificate, export its CA
                        from Settings and trust it in the client. For Node/Bun
                        clients, save it as{" "}
                        <code>~/.config/llama-deck/ca.pem</code> and start the
                        client from this terminal:
                      </p>
                      <Code
                        text={
                          'export NODE_EXTRA_CA_CERTS="$HOME/.config/llama-deck/ca.pem"'
                        }
                        onCopy={onCopy}
                      />
                      <p className="form-help">
                        A desktop backend must inherit this variable too. A
                        publicly trusted custom certificate normally needs no
                        additional CA. Do not disable certificate verification.
                      </p>
                    </details>
                  </>
                )}
                {authenticated && (
                  <p className="form-help">
                    Only authenticated inference routes are shared. Settings,
                    files, downloads and runner administration remain private.
                  </p>
                )}
              </LockedSection>
            </div>
          </Panel>
          <LockedSection
            locked={endpointLocked}
            title="Configure the connection first"
            reason="Provider instructions use the enabled endpoint and API profile catalog."
            action={<Button onClick={onOpenSettings}>Open Settings</Button>}
          >
            <Panel
              title="Provider configuration"
              icon="terminal"
              subtitle="Start with the app’s fields. Configuration files are available below when needed."
            >
              <div className="panel-body">
                <div
                  className="tabs connection-modes"
                  aria-label="Coding client"
                >
                  {(
                    [
                      ["opencode", "OpenCode"],
                      ["pi", "Pi agent"],
                      ["deepseek", "DeepSeek Harness"],
                      ["curl", "cURL"],
                    ] as const
                  ).map(([id, label]) => (
                    <button
                      key={id}
                      className={`tab ${harness === id ? "active" : ""}`}
                      onClick={() => setHarness(id)}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                {!profiles.length ? (
                  <Empty
                    icon="layers"
                    title="No API profiles are exposed"
                    action={
                      <Button onClick={onOpenLibrary}>
                        Open model library
                      </Button>
                    }
                  >
                    Create and enable an API profile in the model library.
                  </Empty>
                ) : (
                  <>
                    <div className="form-field connection-profile-picker">
                      <label htmlFor="connection-example-profile">
                        Profile used in the instructions
                      </label>
                      <Select
                        id="connection-example-profile"
                        value={alias}
                        onChange={(e) => setExampleAlias(e.target.value)}
                      >
                        {profiles.map((p) => (
                          <option key={p.id} value={p.apiAlias}>
                            {p.name && p.name !== p.apiAlias ? `${p.name} · ${p.apiAlias}` : p.apiAlias}
                          </option>
                        ))}
                      </Select>
                      <p className="form-help">
                        Add other profiles using their exact IDs in the catalog.
                        The profile ID is not the GGUF filename.
                      </p>
                    </div>
                    {harness === "opencode" && (
                      <>
                        <div
                          className="tabs connection-client-tabs"
                          aria-label="OpenCode interface"
                        >
                          <button
                            className={`tab ${
                              client === "desktop" ? "active" : ""
                            }`}
                            onClick={() => setClient("desktop")}
                          >
                            Desktop / Web
                          </button>
                          <button
                            className={`tab ${
                              client === "terminal" ? "active" : ""
                            }`}
                            onClick={() => setClient("terminal")}
                          >
                            Terminal
                          </button>
                        </div>
                        <div className="step-list">
                          {client === "desktop" ? (
                            <>
                              <Step n={1} title="Add a custom provider">
                                Open OpenCode Settings → Providers → Add
                                provider → Custom provider.
                              </Step>
                              <Step n={2} title="Fill in the provider fields">
                                <FieldList>
                                  <CopyField
                                    label="Provider ID"
                                    value="llama-deck"
                                    onCopy={onCopy}
                                  />
                                  <CopyField
                                    label="Display name"
                                    value="Llama Deck"
                                    onCopy={onCopy}
                                  />
                                  <CopyField
                                    label="Base URL"
                                    value={config.api}
                                    onCopy={onCopy}
                                  />
                                </FieldList>
                                <p className="form-help">
                                  <strong>API key:</strong> {keyHelp}
                                </p>
                              </Step>
                              <Step n={3} title="Add the model rows">
                                <FieldList>{selectedFields}</FieldList>
                                <p className="form-help">
                                  Add one row for each API profile you want to
                                  use. Copy IDs from the catalog, then save the
                                  provider. Where capacity fields are available,
                                  use{" "}
                                  {profileContext(
                                    selected,
                                    settings.contextSize
                                  ).toLocaleString()}{" "}
                                  context tokens and{" "}
                                  {outputBudget(
                                    profileContext(
                                      selected,
                                      settings.contextSize
                                    )
                                  ).toLocaleString()}{" "}
                                  maximum output tokens for this profile.
                                </p>
                              </Step>
                            </>
                          ) : (
                            <>
                              <Step n={1} title="Store the provider credential">
                                Run <code>/connect</code>, choose{" "}
                                <strong>Other</strong>, and enter{" "}
                                <code>llama-deck</code> as the provider ID.{" "}
                                {keyHelp}
                              </Step>
                              <Step
                                n={2}
                                title="Register the endpoint and profile catalog"
                              >
                                Open{" "}
                                <code>~/.config/opencode/opencode.json</code>{" "}
                                and merge the configuration below, preserving
                                other providers. For this saved-credential
                                route, omit <code>options.apiKey</code>;
                                OpenCode reads the key stored by{" "}
                                <code>/connect</code>. The JSON export instead
                                supports an environment-variable credential.
                              </Step>
                            </>
                          )}
                          <Step
                            n={client === "desktop" ? 4 : 3}
                            title="Select the profile in the conversation"
                          >
                            Open the model picker (or <code>/models</code>),
                            choose{" "}
                            <strong>
                              Llama Deck → {selected.name || alias}
                            </strong>{" "}
                            and send a short message. An existing conversation
                            may retain its previous model. Changing a provider
                            does not change the model selected in that
                            conversation.
                          </Step>
                        </div>
                        <p className="form-help">
                          Field names vary by OpenCode version. The JSON export
                          below uses the OpenCode 1.x format. Use the version’s
                          provider documentation if its form or schema differs.
                        </p>
                        <AdvancedConfig
                          text={config.opencode}
                          onCopy={onCopy}
                          title="Configuration file · OpenCode 1.x"
                          authenticated={authenticated}
                        />
                      </>
                    )}
                    {harness === "pi" && (
                      <>
                        <div className="step-list">
                          <Step n={1} title="Add the custom endpoint">
                            Pi uses <code>~/.pi/agent/models.json</code> for
                            custom endpoints; it does not provide a general
                            custom-provider form. Merge the file shown below.
                            These are the corresponding fields:
                            <FieldList>
                              <CopyField
                                label="Provider ID"
                                value="llama-deck"
                                onCopy={onCopy}
                              />
                              <CopyField
                                label="baseUrl"
                                value={config.api}
                                onCopy={onCopy}
                              />
                              <CopyField
                                label="api"
                                value="openai-completions"
                                onCopy={onCopy}
                              />
                              {selectedFields}
                            </FieldList>
                          </Step>
                          <Step n={2} title="Set the credential">
                            {authenticated ? (
                              <>
                                Set <code>LLAMA_DECK_API_KEY</code> in the
                                environment that starts Pi. In{" "}
                                <code>models.json</code>, <code>apiKey</code>{" "}
                                uses environment interpolation:{" "}
                                <code>$LLAMA_DECK_API_KEY</code>;{" "}
                                <code>authHeader: true</code> sends Bearer
                                authentication.
                              </>
                            ) : (
                              <>
                                The dummy value <code>local</code> is sufficient
                                for this loopback endpoint.
                              </>
                            )}
                          </Step>
                          <Step n={3} title="Choose the profile">
                            Run <code>/model</code> in Pi to reload the custom
                            model file and select{" "}
                            <strong>
                              Llama Deck → {selected.name || alias}
                            </strong>
                            . Use this existing endpoint; Pi does not need to
                            start another llama.cpp runner.
                          </Step>
                        </div>
                        <AdvancedConfig
                          text={config.pi}
                          onCopy={onCopy}
                          title="Configuration file · Pi models.json"
                          authenticated={false}
                        />
                      </>
                    )}
                    {harness === "deepseek" && (
                      <div className="step-list">
                        <Step n={1} title="Open a custom model provider">
                          In DeepSeek Harness, open{" "}
                          <strong>
                            Settings → Models → Add model provider
                          </strong>
                          , then switch to <strong>Custom model API</strong>.
                        </Step>
                        <Step n={2} title="Fill in the connection fields">
                          <FieldList>
                            <CopyField
                              label="Provider ID"
                              value="llama-deck"
                              onCopy={onCopy}
                            />
                            <CopyField
                              label="Display name"
                              value="Llama Deck"
                              onCopy={onCopy}
                            />
                            <CopyField
                              label="Base URL"
                              value={config.api}
                              onCopy={onCopy}
                            />
                            <CopyField
                              label="API protocol"
                              value="OpenAI Chat Completions"
                              onCopy={onCopy}
                            />
                          </FieldList>
                          <p className="form-help">
                            <strong>API key:</strong> {keyHelp}
                          </p>
                        </Step>
                        <Step n={3} title="Fetch and save the profile catalog">
                          Under <strong>Model catalog</strong>, choose{" "}
                          <strong>Fetch available models</strong>, select the
                          API profiles, then choose <strong>Update list</strong>{" "}
                          and save/create the provider. If discovery is
                          unavailable, add these exact fields manually:
                          <FieldList>{selectedFields}</FieldList>
                        </Step>
                        <Step n={4} title="Choose the profile">
                          Select it in the conversation’s model picker. New
                          settings apply to the next request; an existing
                          conversation can retain its recorded model.
                        </Step>
                      </div>
                    )}
                    {harness === "curl" && (
                      <>
                        <p className="form-help">
                          Run on the client computer. This request uses the
                          selected profile and streams its response.
                        </p>
                        {authenticated && (
                          <p className="form-help">
                            First set <code>LLAMA_DECK_API_KEY</code> to the
                            actual key copied from Settings in this terminal.
                            For managed HTTPS, add{" "}
                            <code>--cacert ~/.config/llama-deck/ca.pem</code> to
                            the command.
                          </p>
                        )}
                        <Code text={config.curlFor(alias)} onCopy={onCopy} />
                      </>
                    )}
                    {authenticated && (
                      <Button small icon="shield" onClick={onOpenSettings}>
                        Open API credentials
                      </Button>
                    )}
                  </>
                )}
              </div>
            </Panel>
          </LockedSection>
        </div>
        <div className="stack">
          <Panel
            title="Exposed API profiles"
            icon="layers"
            subtitle="These IDs are what coding clients request."
            action={<Badge tone="neutral">{profiles.length}</Badge>}
          >
            {profiles.length ? (
              <div className="profile-catalog">
                {profiles.map((p) => (
                  <div className="profile-catalog-row" key={p.id}>
                    <div className="catalog-id-row">
                      <strong>{p.apiAlias}</strong>
                      <button
                        className="icon-button"
                        aria-label={`Copy profile ID ${p.apiAlias}`}
                        onClick={() => onCopy(p.apiAlias)}
                      >
                        <Icon name="copy" />
                      </button>
                    </div>
                    <span>{p.name}</span>
                    <div>
                      <Badge tone="neutral">
                        {profileContext(
                          p,
                          settings.contextSize
                        ).toLocaleString()}{" "}
                        context
                      </Badge>
                      <Badge tone="neutral">
                        {p.draft
                          ? `${
                              p.draft.specType === "draft-dflash"
                                ? "DFlash"
                                : "Draft"
                            } · ${p.draft.draftMax} tokens`
                          : "No draft"}
                      </Badge>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <Empty icon="layers" title="No exposed profiles" />
            )}
          </Panel>
          <Panel title="Where work happens" icon="info">
            <div className="panel-body">
              <p className="status-description">
                Llama Deck runs inference. The coding client owns project files,
                terminal commands, permissions and conversation history on its
                own computer.
              </p>
              <p className="status-description connection-help-space">
                Profiles load on demand. Draft models belong to their target
                profile and are not selected separately in the client.
              </p>
            </div>
          </Panel>
        </div>
      </div>
    </>
  );
}
function CopyField({
  label,
  value,
  onCopy,
  prominent = false,
}: {
  label: string;
  value: string;
  onCopy: (value: string) => void;
  prominent?: boolean;
}) {
  return (
    <div className={`connection-copy-field ${prominent ? "prominent" : ""}`}>
      <span>{label}</span>
      <div>
        <code>{value}</code>
        <button
          className="icon-button"
          aria-label={`Copy ${label}`}
          onClick={() => onCopy(value)}
        >
          <Icon name="copy" />
        </button>
      </div>
    </div>
  );
}
function FieldList({ children }: { children: ReactNode }) {
  return <div className="connection-field-list">{children}</div>;
}
function AdvancedConfig({
  text,
  onCopy,
  title,
  authenticated,
}: {
  text: string;
  onCopy: (value: string) => void;
  title: string;
  authenticated: boolean;
}) {
  return (
    <details className="connection-details">
      <summary>{title}</summary>
      {authenticated && (
        <p className="form-help">
          This export reads <code>LLAMA_DECK_API_KEY</code> from the client
          process environment. If you stored the key through OpenCode’s provider
          form or <code>/connect</code>, remove <code>options.apiKey</code> to
          use that stored credential instead.
        </p>
      )}
      <Code text={text} onCopy={onCopy} />
    </details>
  );
}
function Code({
  text,
  onCopy,
}: {
  text: string;
  onCopy: (value: string) => void;
}) {
  return (
    <div className="code-wrap">
      <button
        className="code-copy"
        aria-label="Copy configuration"
        onClick={() => onCopy(text)}
      >
        <Icon name="copy" />
      </button>
      <pre className="code-block">{text}</pre>
    </div>
  );
}
function Step({
  n,
  title,
  children,
}: {
  n: number;
  title: string;
  children: ReactNode;
}) {
  return (
    <div className="step-row">
      <span className="step-number">{n}</span>
      <div className="step-copy">
        <h3>{title}</h3>
        <div className="connection-step-body">{children}</div>
      </div>
    </div>
  );
}
