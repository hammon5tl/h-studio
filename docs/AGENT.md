# Integrated agent

hChat can use local models and variants, including those hidden from harnesses, or a saved external
OpenAI-compatible model connection. It does not require Node or a separate
agent installation. Open a chat, select a model and optionally add a project.
For an internal model, start the provider; the first request loads the selected
configuration through the owned runtime. Text and image jobs share the provider
lifecycle. External models work while the local provider is stopped.

## Model connections

The model selector groups available local model configurations under the device’s
name and saved connections under **remote**. API visibility does not hide a local
model from hChat. Variants show their display name without appending their Model ID. **Add model** connects another hStudio
instance, a local OpenAI-compatible server, or a hosted compatible API. Enter its
API base URL and exact model ID; an API key is optional for endpoints that do
not require authentication or use a custom authentication header. Display name,
provider name/ID, context limit and custom headers are connection options. A
base URL without an API path defaults to `/v1`; a custom API path is preserved.
Do not include `/chat/completions` in the base URL.

Remote endpoints require HTTPS with normal certificate verification. HTTP is
accepted only for `localhost`, loopback or private LAN IP addresses. For local
HTTP, use the host's private IP rather than an mDNS hostname. Redirects and
proxy-environment handling are disabled; credentials are sent only to the saved
endpoint. The client loads public roots and the OS's trusted certificate
authorities. The endpoint's certificate must cover the hostname or IP used in
the URL. There is no skip-verification option. A new chat turn creates a client
with current trust settings; an in-progress turn is not reconnected. Another
hStudio provider can be reached using its **Home → API access** instructions and a loopback
HTTP URL through SSH over Tailscale.

These connections use the OpenAI-compatible Chat Completions protocol. Native
Anthropic or Gemini request formats are not translated; use a compatible
endpoint if offered by the provider. Tool calls must arrive as structured API
function calls. Unknown context limits and reasoning capabilities remain
unknown, rather than being inferred from a model's display name.

Add model and Save model query the provider's model catalogue using the configured
credentials and import metadata only for the exact Model ID. This fills the
context and verified reasoning choices when exposed. A manual context override
sets the client's limit; for a verified hStudio provider it cannot exceed the
currently loaded allocation. Other listed models are never added. The edit form exposes the detected
reasoning levels for that chat. Providers without metadata remain usable manually;
discovery never calls a completion, props or model-load endpoint. See
[model metadata](MODEL_API.md) for the field contract.

A minimal OpenAI catalog can be supplemented by the selected model's native
LM Studio `/api/v1/models` metadata or Ollama `/api/show` and `/api/ps` metadata.
These probes preserve the origin and reverse-proxy prefix, do not follow
redirects, and share an overall timeout and bounded response sizes. They are
optional: an unsupported or failed native probe retains usable catalog data.
Only explicit named reasoning domains establish effort choices; a boolean
thinking capability does not imply a Low/Medium/High selector. A training context
maximum alone is not treated as the current allocation.

Provider credentials are saved separately in `agent/connections/models.json`
under the app's per-user data folder. Unix files use mode `0600` inside a `0700`
directory; Windows uses a protected owner/System ACL. This is permission-protected
storage, not an encrypted credential vault. Session files and frontend model
summaries contain a connection identifier and non-secret metadata, not API keys
or custom header values. Changing the URL origin clears saved credentials unless
new values are explicitly supplied; changing a model or path on the same origin
preserves them. Removing a connection removes its saved credentials;
existing chat transcripts remain. A connection cannot be removed while a chat
is actively using it.

## Sessions and tools

Sessions contain the selected project, internal configuration or external connection,
full transcript, reasoning returned by the model, tool results and
reported token usage. They are
saved under the app's data folder in `agent/sessions`. Closing the window to the
tray keeps a turn running. Quitting cancels active work; opening after a crash
marks interrupted turns and never automatically replays commands.

Right-click a chat in the sidebar to rename it or permanently delete it.
Deletion removes its session file, unfinished temporary saves, in-memory entry
and unsent draft. It uses no trash, recovery journal or undo action. Other chats,
model files and provider connections are preserved. Active turns must be stopped
before deletion. This removes the app's copies; it does not promise forensic
erasure from filesystem snapshots, external backups or the storage device.

The composer contains model, permissions and attachment controls. User messages
appear on the right; assistant responses use the conversation column. The topbar
toggles the conversation sidebar. In the sidebar, a chat’s **Project** submenu
assigns it to a project or removes its current assignment. A model or project can
be changed in the same idle chat without clearing its transcript or unsent text.
Changing a project updates the workspace folders and the scope for edits without
approval. Global tools and instructions live in **Settings → hChat**. Earlier messages do not grant permission to change a previous project.
The model selection belongs to that chat, including changes between internal
and external models. Sending a conversation to an external model sends its
current instructions, retained conversation and required tool results to that
endpoint. File and terminal tools still execute on the computer hosting hStudio, with that chat's permission mode.

File reading, file editing, terminal and internet tools are enabled by default,
including chats without a selected project, and can be disabled independently
in **Settings → hChat → Tools** for all conversations. Changes apply to subsequent
turns. Disabled tools are absent from requests and rejected by execution,
including Full access mode. Skills remain optional. File tools
accept absolute paths; relative paths use the selected project or the account's
home folder. Reads and edits are bounded, existing-file writes require exact
expected content, and cancellation terminates command descendants.

Internet tools search the web and fetch public HTTPS pages. Search uses Exa's
anonymous hosted MCP endpoint, or an optional SearXNG HTTPS server with JSON
search enabled. The public-page network restrictions and output limits apply in
both permission modes.

## Permissions

New chats use **Ask for approval**:

- File reads, directory listings and text searches use the account's OS access
  without asking for approval.
- File writes and edits inside the selected project run without approval.
  Changes outside the project, or any change without a project, ask for approval.
  Resolved paths determine the scope, including symlink targets.
- Project terminal commands can run without approval only inside an enforced
  sandbox with project-only writes and no network. Broader execution requires
  approval of the exact command. If the OS sandbox is unavailable, commands ask
  for approval rather than running unrestricted automatically.
- Every internet query or page request asks for approval.

**Full access** runs file, terminal and internet tools without those approval
prompts, including outside the project. OS permissions, output/time limits,
concurrent-edit protection and cancellation still apply. This mode does not
request administrator rights or install a service. Changing mode requires an
idle turn. Denied approval becomes a tool result, not a successful operation.

Terminal commands use Windows PowerShell on Windows and POSIX `/bin/sh` on
macOS/Linux. The tool schema states the active shell, including when the custom
system prompt is empty. Windows commands run without an extra console window;
the child uses UTF-8 pipe input/output so Unicode paths and command results are
preserved. This does not change the encoding chosen by commands when they write
files, and it does not add permissions or load the user's PowerShell profile.

The project shell sandbox uses macOS Seatbelt (`sandbox-exec`), Linux
Landlock with a syscall filter (kernel Landlock ABI 3 or later), or native
Windows ProcessContainer through the bundled Microsoft MXC Rust SDK. On
compatible Windows 11 hosts, project commands run with read access to local
drives under the user's OS permissions, project-only writes, denied network
and host pipe access, isolated UI resources and no registry writes. Pre-existing
hard links in a project require approval; newly created link escapes are denied
by the native filesystem policy. Network-share projects require approval.

Windows first probes the requested policy and actually starts the isolated
PowerShell before permitting automatic execution. Unsupported OS builds or
unusable sessions request approval; a failed sandbox never silently runs the
command unrestricted. MXC is linked into the app and needs no separately
installed SDK, service, extra account, administrator setup or host ACL grants.
Full access also stays within the active provider account's OS permissions.

Windows PowerShell uses UTF-8 and process-local execution-policy settings;
no persistent PowerShell policy is changed. Cloud/API-token environment
variables from the GUI are not inherited. Native ProcessContainer's default
UI subsystem restriction is adjusted only enough for PowerShell to initialize;
clipboard, input injection and external UI resource access remain denied.

The SDK is pinned to 1.0.1. Its stable JSON execution contract is used through
the SDK's in-process raw adapter to explicitly set
`fallback.allowDaclMutation=false`; the typed request API does not expose this
control. Only the native `base-container` tier is accepted. No ACL-mutating
or unrestricted fallback is enabled. The app probes the equivalent typed policy
and the actual execution request remains fail-closed if native support changes.

The Windows before-login provider uses the same Windows account as the desktop
app. Its fixed system bootstrap creates a passwordless logon, reduces the token to
normal-user privileges and starts the whole provider on a private noninteractive
desktop. The provider and its tools never run as SYSTEM. Model, project and user
folders retain their existing permissions; no broad service ACL is added.
Encrypted personal EFS/DPAPI data and mapped drives can still need an interactive
sign-in. See [startup access](STARTUP_ACCESS.md) for the detected restrictions.
The native sandbox is probed in that actual session before automatic execution;
a failed probe continues to require approval.

Windows unconfined/approved commands are created suspended, assigned to a
kill-on-close Job Object, then resumed through documented Win32 APIs. This
prevents a fast descendant from starting before the cancellation group exists.
The native confined backend establishes its own containment before execution.

Missing or unusable sandbox support on macOS/Linux uses the same approval
fallback. Linux confines writes with Landlock and blocks network/IPC access and
filesystem metadata operations that the kernel cannot scope to a project. A
command needing those operations must request broader execution with approval. Shell commands needing access outside the sandbox can request
`outsideProject: true`; this never bypasses Ask-mode approval.

Native tool calling depends on the model's chat template. The local runtime is
asked to parse its native tool format into API calls. A model response that
contains tool-call markup as ordinary text is reported as a compatibility error;
it is never interpreted as a command to execute. Invalid, incomplete or
interrupted tool calls do not run. Tool preparation, approval, execution and
results are streamed separately from response text.

The app's detected reasoning effort levels appear in the model selector when
available; otherwise it uses the profile/model default.

## Skills

Six system skills ship with the app: **Create skill**, **Create plugin**, **Install skill**,
**Review agent**, **Image generation**, and **hStudio Docs**. They use the
[Agent Skills format](https://agentskills.io/specification), with `SKILL.md`
frontmatter and optional supporting resources. Full bodies load only when needed.
Review agent is a review pass by the current model; it does not spawn another agent.
hStudio Docs reads offline documentation bundled with the same app version.

**Image generation** exposes `generate_image` to text models after setup in
**Extensions → Skills → Image generation**. Select **Local** and an installed
image model configuration, or **Remote** and a complete OpenAI-compatible image
endpoint URL (for example `/v1/images/generations`). The remote model ID and API
key are optional when the endpoint supplies its own defaults/authentication.
Configuration uses stable local profile IDs and private host storage; secrets
are never added to the skill instructions, model context or tool arguments.

The brief skill index, skill search results and loaded instructions include the
current setup status. Missing/unreadable configuration or disabled Internet for
a remote target tells the model the exact setup action to explain; it should
not search for replacement plugins. Status contains no endpoint URL or key and
is refreshed on each request.

The tool is advertised only while Skills and this system skill are enabled and
a target is configured. Remote generation additionally requires Internet and
asks permission in Ask for approval; local generation follows the local provider
lifecycle without a network approval. It generates from text, not reference-image
editing. A successful result is already attached to the chat and returned
as small metadata with `attached: true`, not base64 tokens. The text model does
not need to call `attach_file` again. Reusing a valid artifact URL from the same
chat returns the existing attachment without creating another file; references
from another chat or desktop-only previews are rejected. Local progress uses the existing percentage
and preview display. Its frame keeps a 256 px short side regardless of the output
resolution, preserving the aspect ratio and shrinking to fit narrow viewports.
Remote services may not report intermediate progress.

Image configurations can save a default size independently of the package's
native dimensions. An explicit request size takes precedence, then the saved
configuration size, then the package default. This applies to direct hChat
generation, the local image skill and the images API. Local engine phases
(model loading, prompt encoding, generation and decoding) remain ephemeral
progress state; they do not add messages or tokens to the conversation.

Native weight-transfer counters are shown separately from sampling. The image
engine can transfer several batches: `stagePercent` is the current batch's
percentage and `loadingPart` identifies it. Both are cleared when that transfer
ends. Prompt encoding, GPU preparation and decoding remain indeterminate when
the engine supplies no total; no elapsed-time percentage is invented.

Text inference finishes before the tool runs. The local gateway releases that
completed request before image admission. If image placement needs memory, only
idle text models may be unloaded; another active request prevents the image job
from taking over. The provider remains running, image resources are released
when the job ends, and the next text request reloads the original text model if
needed. No tools are replayed and no generation request is automatically retried.
Failures remain tool errors; a genuine text reload failure follows the ordinary
chat error path. Stop response, provider stop and service shutdown cancel local
image work using the same owner and cancellation controls.


Manage packages from **Extensions → Skills**. **Settings → hChat → Tools**
contains the global Skills switch and a **Manage skills** link. The app discovers project `.agents/skills` folders,
its private `agent/skills` folder and previously configured session folders.
Creating or downloading a folder is separate from installing it: local imports
and exact reviewed marketplace installations always ask for confirmation, including
in Full access. Packages are copied without executing scripts or install hooks;
changed packages must be reviewed again. Loading a skill grants no additional
filesystem, network or command permissions.

## Returning files

`attach_file` copies an existing file into the conversation so the user can
download it. Image attachments preview inline. Relative paths start in the
project folder or the user's home folder. Ask mode requests confirmation before
making the file available in the chat. Each file can be up to 10 MiB.
Attachments are stored privately and removed when their chat is deleted.
Historical generated images remain available in their conversations.

## Inline references

Chat messages and reasoning can contain clickable web links, host file paths and
references to hStudio pages, skills, plugins, models, conversations and projects.
Each explicit reference has an inline type icon, accent color and underline.
Use Markdown links, for example `[report](./report.txt)` or
`[Settings](hstudio://page/settings)`. Ordinary mentions, bold names, inline
code and bare filesystem paths remain text. Literal web URLs use standard
Markdown/GFM link recognition.

References are resolved by the interface. A compact formatting instruction is included in agent requests and token estimates, even with an empty custom System prompt. No per-object destination catalog is injected. Unknown or ambiguous
destinations are not guessed. Internal links navigate or open an existing detail
dialog; displaying a link does not start setup, load a model or execute a tool.

File references in desktop chat refer to the computer hosting the conversation.
Files are read only when opened, under the provider account's OS access and the
app's file safeguards. File links open a preview; folder links open the system
file manager directly. Right-click a file link or attachment to reveal its
location, or use Command-click on macOS and Control-click on Windows/Linux.
In Chat sharing, host paths, app pages and other host
references remain plain text. Only web links and the conversation's existing
attachment previews and downloads remain interactive there. Web links open
externally and model-supplied remote images are not fetched merely because they
appear in a response.

## Prompt weight and context

New chats start with an empty, editable System prompt field.
An empty field sends no system-role message, including no hidden
app-default or operational prompt. Tool permissions are still enforced by the
app. Optional skill discovery and compacted conversation context use ordinary
user-role context when the system prompt is empty. Explicitly cleared prompts stay empty
after reopening.

Only enabled tool schemas are
included; enabling Skills adds its schema and index. Project content and entire
skill manuals are not injected at session creation. Completed-turn reasoning remains
visible in history but is omitted from subsequent user turns; reasoning needed
by an unfinished tool loop is retained.

The Tools panel estimates the added core instructions, tool definitions and skill
index, including each capability's incremental cost and loading each skill.
Unsaved chats use the same estimator without creating a stored session. Opening a
chat, changing its model and viewing estimates never contact a model endpoint.
The pinned runtime wakes sleeping models even for input-token requests with
`autoload=false`, so background estimates stay approximate. An explicit Send
uses the model's tokenizer and chat template for exact request/context budgeting
when the local or verified remote hStudio provider advertises input-token
counting; reported provider usage remains the source of actual consumed tokens.

If exact counting is unavailable, including other external providers, the interface
labels an estimate based on actual UTF-8 request bytes divided by three and
rounded up. Draft text and skill-body load costs remain estimates. The retained
request includes project instructions, tool schemas/results, current-turn
reasoning and the current conversation checkpoint. Disabling Skills updates the
request and its count; it does not erase messages or tool results already in the
conversation. Text attachments explicitly become user-message content and
contribute to context.

The provider's reported `usage` is shown separately: the latest request's input
and output, cumulative request input/output and reported reasoning/cache details
when present. Repeated streaming usage snapshots are not added as token deltas.
Missing or interrupted usage is marked incomplete rather than presented as an
exact zero; reasoning/cache details are subsets, not extra tokens added again.

Streaming has an 8 MB (8,000,000 bytes) limit on each assembled SSE data event,
not on the total reply, generated text or accumulated tool arguments. Multiple
`data:` lines belong to the same event and count together, including their joined
newlines. Incomplete physical lines are also bounded (with space for the SSE
prefix); heartbeat comments and ignored fields do not accumulate toward later
events. HTTP chunk boundaries do not affect the limit. Both generation and
compaction share this decoder. An oversized event reports a transport error and
never executes pending tools; received content and known usage remain recorded.
The local gateway shares the event and line budgets and withholds incomplete
data frames before forwarding them. If the native socket stops halfway through
a JSON event, the gateway can still send a complete error event.
Non-streaming JSON responses have no equivalent byte cap. Existing context,
cancellation, tool-validation and saved-transcript limits remain independent.

For known model contexts, compaction is automatic before an input request gets
large and while streamed reasoning, text or tool arguments approach the working
budget. The current task can span multiple checkpoints without another user Send.
A stream is paused before the hard limit; the same model writes a tools-free
checkpoint, then the task resumes from it. A length finish uses this path only
when measured or estimated occupancy has reached the same working threshold.
One provider context-overflow rejection can also recover through this path. The
summary preserves objective, requirements, decisions, execution state and next
steps. Exact latest user text and a deterministic tool-result ledger accompany
it. Incomplete tool arguments are never executed; confirmed actions are not
replayed by the harness.

Input/stream thresholds reserve a quarter of context (256–8192 tokens) plus a
128-token margin for summarization. This reserve does not cap the internal
model's response: generation can use remaining context while live compaction
monitors it. Input, summary and checkpoint validation use the model's tokenizer
when the local or verified remote hStudio provider advertises input-token counting.
Summary generation disables thinking through the native template switch for
internal models and verified hStudio connections advertising input-token support.
Other external providers do not receive that extension. The summary prompt sets
a concise word target proportional to its fixed output-token allowance, while
keeping every checkpoint section. Unknown context has no invented automatic
budget and must be supplied for compaction on generic external providers.

A cold internal or verified hStudio Auto model is sent no provisional output
cap. Once the request loads it, the agent reads its fitted context allocation
from the authenticated catalogue, with a brief cancellable retry for delayed
metadata. If the allocation remains unavailable, the request is stopped with a
visible error before any tools run. Native prompt progress supplies exact input
occupancy when available, without being treated as reported billing usage.
The verified `token-progress` extension supplies cumulative generated-token
counts during streaming, so native output does not depend on a character-based
estimate. Providers without that extension keep the estimate until usage arrives.

An output-token limit with spare context preserves the partial answer and can
continue it twice, independently of compaction. The request-only continuation
cue retains unfinished reasoning as quoted reference data, including for
templates that discard earlier reasoning before a new user message. It adds no
saved user turn or authorization. Truncated tool calls are never executed or
forwarded; a new complete call is required. Generic external output-budget
compatibility is retained. Each assistant saves its generation finish reason;
compaction markers save the trigger, allocated context, working threshold,
input/output occupancy and whether those counts were estimated. These
diagnostics never enter model input.

Checkpoints replace only working input, never the saved transcript. They are
quoted user-role reference data, not system instructions or authorization. A
checkpoint is committed only after its four sections are complete and its next
request leaves room to continue; failure/cancellation keeps the prior checkpoint.
If a summary reaches its output limit, only that tools-free summary is retried
once with a shorter word target and the same token budget. The original task and
its tools are not replayed. If the retry also fails, the prior checkpoint and full
history remain intact. Both attempts' reported usage count toward cumulative
spend. Output compactions have their own limit per turn. The turn continues
through tool calls until the model gives a final answer, you stop it, or an
error occurs.
Compaction appears as an expandable work row with a shine while it runs.
Oversized exact user tasks or unusable summaries produce a visible saved turn
error.

## Internet and trust

Web search works without an account or API key using the
[official Exa MCP service](https://exa.ai/mcp). Anonymous requests have public
rate limits; the app reports quota and provider failures instead of fabricating
results. Ask mode requires approval of the query; Full access authorizes
internet requests for that chat. This uses a hosted search provider separately
from the selected inference connection. It receives the shown query and
your public IP, not the full conversation. Review queries for private information;
the app does not automatically attach project files. Search highlights
keep returned context small; page reading is a separate request that also asks for approval in Ask mode.

To use your own search provider, enter a SearXNG HTTPS address in Tools; many
public instances disable JSON requests. Clear the address to return to Exa.
Wikipedia remains a separate knowledge search, not a claim of general web
coverage. Page reading and Wikipedia also need no API key. See the
[SearXNG Search API](https://docs.searxng.org/dev/search_api.html) and
[MediaWiki Search API](https://www.mediawiki.org/wiki/API:Search/en).

HTTP inference never grants agent tools to remote clients. Agent execution is
owned by the desktop, even when the runner is an optional before-login service.
It is not part of the inference gateway or headless control protocol. Public web
tools reject private, loopback, link-local and reserved addresses, validate and
pin DNS results, recheck redirects, bound content and do not forward the app's
credentials or proxy environment. Chat messages and reasoning render Markdown,
including headings, lists, tables and fenced code. Model HTML is not executed;
images become explicit links instead of automatic network loads.

The protocol follows the bundled llama.cpp server's
[chat-completion and tool-calling API](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md).

## Conversation work log

Each user turn groups assistant commentary, reasoning and tool operations into a
compact work log. A tool call and its matching result share one expandable row;
its summary shows the command, path or query. Reasoning and detailed tool output
remain available through disclosures. Approval controls stay outside the
collapsible log so they cannot disappear when the log is closed.

While a turn is active, its log opens and shows `Working for …`. On successful
completion it changes to `Worked for …` and closes; the final assistant answer
stays visible below a subtle divider. Cancelled, failed and interrupted turns
have distinct labels and do not promote partial text to a final answer.

A completed generation with no answer and no structured tool calls is recorded
as a turn failure, including when only reasoning was returned. Partial output
and reported usage remain available. The app does not retry automatically or
repeat tool actions to conceal an empty result.

Turn start, elapsed duration, outcome and the generation speed reported by the
engine are stored in the transcript. Elapsed
time includes tool execution and approval waits. These fields never enter model
requests or token counts. Old transcripts without timing data remain readable;
the app does not invent their duration. A crashed turn is marked interrupted,
without assuming when it stopped or replaying its tools.

Only the latest turn of an idle chat can be edited or regenerated. Its messages
leave the transcript and the model's context in the same saved change that adds
the new message, so a refused send keeps the previous answer. If the new turn
fails, is stopped or loses the app before the model answers, the replaced turn
returns above it. Files attached to the edited message are kept. A checkpoint
written during the replaced turn is discarded, and the earlier history is sent
in full again until the next compaction. Files produced by a replaced answer
remain in chat storage until the chat is deleted.


## Model activation and memory

Selecting a model or opening a chat only changes desktop session state. Chat
loading/switching is initiated by Send. The provider control panel also permits
explicit manual loading and unloading without sending an inference prompt.
The native router keeps up to the configured maximum loaded models (two by
default), with request-aware eviction and the existing idle timeout. Reported
host allocations participate in RAM admission, including known CPU spill from
dedicated-GPU profiles. CPU/Metal allocations share memory only when reported
footprints fit; otherwise an idle peer is released, or new work waits for an
active peer. Native scheduling also checks dedicated-device capacity.
Runtime model states feed the status control:
ready models show their profile name; loading/unloading phases show their names;
sleeping/unloaded models leave the control at Provider online. Matching router stop
logs supplement the pinned catalog, which has no unloading state of its own.

Native router SSE supplies sanitized per-stage load counters through
`h_studio.runtime.loadProgress` and `loadStage`. Main weights, the vision
projector and the draft model retain separate counters. This passive observer
does not load models or postpone idle release. hChat exposes those values only
on its loading marker; they never enter inference messages or add prompt tokens.
Readiness and failures continue to follow the actual request/lifecycle state.

The context ring shows occupancy of the current request, including streamed
reasoning, text and tool arguments. Existing stream refreshes update it every
120 ms without extra model/tokenizer requests. Live estimates are marked with ~;
reported usage replaces them, with input/output cache/reasoning counted once.
An early usage snapshot does not freeze later progress: only subsequent
unreported output is estimated. Cumulative spend and draft text do not fill the
ring. Model changes invalidate stale counts; successful compaction installs the
smaller working-context count. Rich usage details remain in Tools.
When no current measured count exists, the ring falls back to the passive
request estimate (instructions, enabled tools and retained conversation), also
for an unsaved chat or stopped/unloaded runner. The tooltip marks it Estimated;
known current usage takes precedence. No model/tokenizer endpoint is contacted.

RAM and VRAM budgets apply when a model loads. Auto leaves extra room for
working buffers. An allocation failure reported by the runtime ends the
affected request with an error in the chat. With protection enabled, idle
models unload and busy models finish their current requests before unloading.
The provider stays online. Sending a new message starts a new request.
See [memory protection](PROFILES.md#memory-protection).
Provider context defaults to Auto and new profiles inherit it. Its actual fitted
allocation is read after loading; the internal Auto sentinel is never published
as a token limit. Explicit context sizes and Model limit remain available.
They are not a guarantee that a model fits the host.

Internal models and external hStudio models advertising `prompt-progress` can
show a temporary, non-expandable `Loading (X%)` indicator while evaluating each
request, including requests after tool results. It disappears when evaluation
finishes and does not divide reasoning/tool activity groups. Completed or
interrupted evaluations do not leave transcript rows. The native processed
cursor already includes cache hits. This telemetry is excluded from token
accounting, model input and compaction summaries. Missing telemetry does not
invent a percentage. The current loaded allocation is refreshed for verified
hStudio connections after reloading, preserving a smaller manual client limit.

Message creation timestamps are persisted separately from model-visible content.
Date and time appear beside Copy, using the user's locale.
Old messages without a reliable timestamp do not receive a fabricated date.


Important provider errors appear in a dismissible notice above the page.
Toasts start below the full height of these notices, including when scrolling
or navigating.

Streaming Markdown fades only newly appended text; settled text remains unchanged.
A growing reply is split into its top-level Markdown blocks, and only the last
block is parsed and highlighted again. Footnotes and reference-style links apply
to a whole reply, so they resolve when it is complete.
Reasoning disclosures show a one-line content preview when collapsed and Reasoning
when expanded. The active turn heading and currently streaming reasoning or
executing tool heading share a moving shine with their chevrons. Completed and
approval-waiting rows do not shine. Animations respect reduced motion. Empty tooltip content produces no tooltip or
focus wrapper; disabled controls use a single explanation.

Power draw remains visible when unavailable. On macOS, the eye control opens an
explicit authorization dialog for the optional root-owned launchd sampler. It
uses fixed powermetrics GPU sampling arguments, no password storage or sudoers
changes, and persists across restarts. The same dialog removes its daemon and
files without affecting inference services, models or user data. Unavailable or
stale readings stay unknown. The value is GPU power, not whole-computer power.

Internal chat sends require a ready inference API, not merely an active process;
starting/stopping operations keep Send and Enter gated. External providers do
not depend on the local runner. Chat runtime notices/errors use toasts at the
upper right rather than static conversation banners; modal form errors remain
inside their dialogs.

Internal controls use the default arrow cursor in enabled and disabled states.
Enabled text-entry fields and editable text areas use the text cursor. Native
window resize edges retain their directional resize cursors.

A shared Presence component retains toast, important-notice and approval content
for its exit transition; keyed updates do not replay entry. Height transitions
move neighboring content. Important-notice height updates the toast CSS origin
directly, avoiding whole-app React renders on every animation frame. Collapsed
chat sidebars stay mounted but inert/hidden and keep their scroll position.
The runner's hover roll applies only when the status and action labels differ.
Page changes fade and travel 8 px along the rail order over 220 ms. Direction is
set only when navigation commits, including history and settings save/discard.
Relative positioning keeps fixed controls viewport-anchored; captured scrollbar
geometry follows the moving page. Reduced motion disables the page transition.

The hChat composer also renders without a saved chat. Native `agent_draft`
provides canonical defaults without persisting a session or loading a model.
Model and permissions can be configured on that draft; a project can be chosen
through the sidebar. Instructions follow the global hChat settings. The first
send creates/selects the saved chat and applies its configuration.
New chat opens a draft, rather than adding an empty sidebar entry. Draft text
and configuration survive page changes within the app, and send retries reuse
the created chat while retaining unsent text on failure.

Turn failures remain visible after the work flow, outside its disclosure.
`turnError` persists with each user turn, including interrupted turns. Rejected sends persist separately as
`sendError`, without adding an unsent message to model history or changing an
active turn. An accepted send clears that error. These UI metadata fields stay
out of inference requests; cancellation is not shown as an error. Toasts remain.

## MCP integrations

The Plugins page manages explicitly authorized local stdio and remote
Streamable HTTP servers. The chat exposes compact catalog search, paginated
tool discovery, reviewed setup requests and a generic tool call. Server schemas
are loaded on demand; large annotation-only schema text is compacted for model
discovery while full schema validation remains on the host/server.

Ask mode requires approval for MCP calls; Full access uses already authorized
connections. Setup, skill imports and account authorization stay explicit in
both modes. Remote browser chats can use configured tools but cannot install
servers or write integration credentials. A setup request can wait for a ready
connection before continuing the same agent task.

Skill discovery is enabled for new chats, preserves existing saved choices, and
uses a short upfront index plus paginated search for larger libraries. Skill
bodies are loaded separately. See [chat integrations](INTEGRATIONS.md) for setup,
private runtime installation, OAuth, ownership and lifecycle behavior.
