# Architecture

Llama Deck is a local model runner with a desktop control room. Each release includes its pinned llama.cpp inference runtime. The application code uses the MIT license; model files, llama.cpp and operating system components retain their own licenses.

## Shared implementation

| Layer | Choice | Responsibility |
|---|---|---|
| Desktop shell | Tauri 2 | Native window, file selection, tray and login startup integration. |
| Interface | React, TypeScript, Vite | Status, model library, discovery, and connection instructions. |
| Core | Rust | Settings, filesystem scanning, GGUF headers, HTTP, downloads, process ownership and telemetry. |
| Inference | Bundled, pinned `llama-server` executable | Model execution and the OpenAI-compatible API on loopback port 8082. |

The same Rust core and interface sources are built for Linux x64, Windows x64 and macOS on Apple Silicon (arm64). These are the three release targets; Intel Macs are outside the release matrix. Platform-specific adapters handle the small parts that differ, rather than maintaining separate applications. Tauri uses the operating system WebView; it does not bundle Chromium. See the [Tauri architecture](https://v2.tauri.app/concept/architecture/).

Model weights remain outside the application bundle. After installing a release, the user downloads or scans a model, exposes its API profile and starts the router; no separate inference executable needs to be installed or selected. The build script compiles the pinned llama.cpp revision and packages the resulting runtime, its libraries and license notices. Changes to that revision are application release changes.

## Runner ownership

Llama Deck owns one runner lifecycle and starts its bundled inference process with structured arguments, not a shell command assembled from model names. The GUI's Start and Stop actions control that complete runner; a headless process is not kept idle after an explicit Stop. It binds to `127.0.0.1:8082` by default. External coding harnesses connect to this endpoint. Llama Deck does not silently take ownership of an existing operating system service or change its ports, files or GPU settings.

The router starts without preloading weights. Enabled API profile aliases are its catalog; inference requests select and load a profile, with one main profile resident at a time. There is no manual GUI load/unload action. Start, stop and state are explicit; an HTTP health result alone cannot prove that model weights are loaded or that inference is using the GPU.

The integration boundary is llama.cpp's [server API](https://github.com/ggml-org/llama.cpp/tree/master/tools/server). Endpoint availability and response shapes vary by runner revision. Unavailable statistics are displayed as unavailable, rather than converted to zero or fabricated. Router health, model readiness, request activity and process ownership are separate facts.

## Model library and exposure

The library is an index of paths selected by the user. Scanning reads GGUF headers and file metadata; it does not copy, move or modify model weights. Adding the LM Studio model directory is therefore a useful interoperability path. Permissions still apply: a system service with `ProtectHome=true` cannot read an ordinary home-directory library merely because a desktop scanner can.

Discovery is not a compatibility certificate. Draft models, multimodal projectors and individual shards are not independent chat models. A profile must point to the right complete artifact set and use settings supported by the bundled runner. Context allocation, KV cache, backend, GPU layers and speculative decoding belong to a runnable profile, not to a directory name.

Disk capacity and VRAM are tracked separately. Multiple models can remain on disk while only one fits on a 24 GB GPU. Closing a chat or unloading a model does not delete its files.

## Discovery without another app's marketplace

The public catalog integration queries Hugging Face directly. LM Studio's documented Discover flow also uses Hugging Face; embedding LM Studio's proprietary interface or relying on an undocumented private catalog is unnecessary. Existing LM Studio GGUF downloads remain ordinary local files. See [LM Studio's download workflow](https://lmstudio.ai/docs/app/basics/download-model) and [app terms](https://lmstudio.ai/app-terms).

The intended public Hub flow is:

1. Search model repositories through `/api/models` with a GGUF filter.
2. Read a repository's resolved commit and file metadata, including sizes and LFS SHA-256 where available.
3. Select an artifact explicitly; pin the resolved revision in its download URL.
4. Stream into a temporary file, verify the size and published SHA-256, then rename it into the library.

A Git blob ID or Xet hash is not necessarily the SHA-256 of the downloaded bytes. Missing verification metadata must be reported rather than invented. Private/gated repositories and license acceptance are separate account flows; the public catalog does not bypass them. Sources: [Hub API](https://huggingface.co/docs/hub/api), [repository file metadata](https://huggingface.co/docs/huggingface_hub/en/package_reference/hf_api), [file downloads](https://huggingface.co/docs/huggingface_hub/en/package_reference/file_download).

## Telemetry and sessions

Machine telemetry describes the computer running Llama Deck. A remote HTTP endpoint does not automatically expose the remote host's RAM, GPU temperature or process list. Such fields remain unavailable without a separately implemented host adapter.

The application can observe inference activity and timings returned by its runner and requests observed by the runner. It cannot reconstruct all conversations, tool executions or project names from a llama.cpp slot. External agents own their history. A model's decode rate, prompt-processing rate, time to first token and total request duration are different measurements; the interface must label them separately.

## Startup and shutdown

**Runner before login** is the first startup setting, off by default. It applies
immediately and controls future Linux systemd boot startup, without starting or
stopping the current runner. While enabled, the other desktop startup values are
true and locked: app login startup, tray startup, runner startup with the app, and
close to tray. Disabling boot startup leaves those values true and editable.

With boot startup off, each desktop option can be configured normally. **Start
runner with app** does not register a login entry by itself; it invokes the same
idempotent Start action when the app opens. **Start in the system tray** applies
only when app login startup is enabled. Source development preserves an existing
native startup entry instead of registering a Vite-dependent executable.

The [Tauri autostart plugin](https://v2.tauri.app/plugin/autostart/) supports desktop
login startup. [Tray events differ on Linux](https://v2.tauri.app/learn/system-tray/),
so a tray context menu is the portable way to show the window or quit. Desktop
environments may require an AppIndicator extension. The app remains usable from
its normal launcher when a tray is unavailable.

The normal desktop owns its bundled inference process as the signed-in user.
It needs no installed OS service. Every Start path, including tray and app startup,
uses this ordinary runner while **Runner before login** is off. The process action
and settings gate serialize mode changes, so a delayed startup scan cannot revive
an old owner after Stop or a completed transition.

Enabling before-login startup is an explicit, stopped-only transaction: preserve
the desktop startup choices, configure native integration through OS approval,
and select that service as the runner owner. Opening the app never installs it.
Turning the option off removes the native integration, restores the saved desktop
choices, and returns ownership to the desktop. The initial scan, tray and GUI use
the same Start/Stop path. An existing live service is reused; no parallel engine
is launched. Linux systems without systemd can still use ordinary inference.

Linux uses systemd as the normal user, with a private same-user socket and fixed,
scoped PolicyKit controls. macOS uses a system LaunchDaemon as that same user,
with a root-protected owner-only activation socket and private control channel.
Windows uses SCM with a passwordless virtual account, restricted service rights
and authenticated local named pipes. Shared controller code owns framed commands,
supervision and complete shutdown. OS-specific modules register and authenticate
the native owner; the HTTP inference API cannot administer these integrations.

Native removal is scoped to app-created integration. Windows journals exact ACL
additions across historical paths and reverses those rights, preserving unrelated
permissions. Unix cleanup removes known managed system artifacts, released IPC
files and verified service caches without recursively deleting user directories.
Unknown files, models, downloads, credentials and source remain intact. See
[service lifecycle and removal](SERVICES.md) for the native scope and migration
limits. A stale Unix socket is removed only after exclusive ownership of its
private lock proves the old runner has exited.

The tray's runner action uses that same control path. Its label changes between
Start, Starting, Stop and Stopping, and transitions disable the action. An icon
badge is green when ready, amber during transitions and red for an active error;
a stopped runner has no badge. Native polling uses a lightweight private status
request and continues independently of the webview, without scanning model files
or collecting a full telemetry snapshot.

Model search, metadata inspection, file scanning and downloads belong to the
desktop app. A service-backed snapshot combines the runner's telemetry with the
desktop's library and download jobs. Stopping inference does not cancel a model
download or discard its progress; quitting the desktop ends its download session.

The desktop persists its download queue separately from the headless runner's
settings. Pause and Resume operate on one stable job ID and original destination;
retrying never creates another history card. A bounded, atomically replaced
journal records the pinned revision, expected SHA-256 and progress. Opening it
does not access the network: interrupted jobs return paused with progress based
on the actual partial file. Explicit Resume uses the original folder even if the
default download folder changed. Invalid journals are preserved separately before
starting a new queue; they do not delete partial files.

Quitting with active downloads asks whether to pause and quit. Confirming waits
for checkpointed workers before stopping the runner and exiting. A failed
checkpoint leaves the app open. Closing into the tray keeps downloading. After a
crash, the same local queue returns paused; resuming is explicit rather than
automatic. Completed-file fingerprints avoid rehashing all large models at startup;
an uncertain existing completion is verified against SHA-256 on explicit Resume
without overwriting it. This follows the single-item paused/interrupted model of
[Electron's download API](https://www.electronjs.org/docs/latest/api/download-item)
and [HTTP range semantics](https://www.rfc-editor.org/rfc/rfc9110.html#name-range-requests),
without adding Electron or changing inference providers.

## Trust boundaries

The frontend receives structured data and invokes a small set of Rust commands. It does not receive an unrestricted terminal, filesystem or remote administration capability. The native core validates paths and inputs at the boundary. Remote model descriptions are data; they are not shell instructions or frontend HTML.

Public downloads contact Hugging Face only when invoked. External harnesses contact the app's inference endpoint. The design has no required account, analytics service, automatic model update or online license check. An optional catalog can become unavailable without invalidating local GGUF files or the installed app. See [offline operation](OFFLINE.md) for what must be archived to reproduce an installation.

The application has no embedded chat or coding harness, terminal or project file tools. External harnesses retain their own workspaces and permission controls. Running a harness on the same Linux machine requires only its normal installation and the local provider connection.

## LAN and HTTPS inference boundary

The optional gateways own separate LAN HTTP and Rustls HTTPS listeners with a
shared CSPRNG Bearer key. LAN HTTP additionally accepts only private/loopback peers,
rejects browser-origin requests and requires explicit opt-in. It forwards only explicit OpenAI inference routes to the private loopback engine. Admin/control routes and the private Unix socket are never forwarded. Credential material is separate from settings and excluded from snapshots and provider exports. Local CA trust and external routing are explicit setup steps; see [remote access](REMOTE_ACCESS.md).

Filesystem scans and process transitions run on blocking workers. Brief state locks and independent frontend busy states keep navigation and unrelated operations responsive. Changing a running router's catalog requires stopping it, because llama.cpp reads its profile INI at startup. The app preserves profile configuration when a model directory is temporarily unavailable.

Per-profile INI sections use llama.cpp's native router options, including `ctx-size`, sampling, `model-draft`, `spec-type` and speculative draft settings. Baseline allocations use batch 512, micro-batch 256, f16 KV caches and fit disabled, so automatic memory fitting does not silently shrink the configured context. Profiles can override flash attention and fit; DFlash defaults to flash attention enabled. These are operational defaults, not a guarantee that every model/context fits a device.


The Settings page keeps a separate draft. Its save bar remains visible while
scrolling; leaving the page requires Save or Discard. Closing that dialog cancels
navigation and retains the draft. Save failures remain on Settings, and edits
made while saving are not overwritten by the earlier save result. Disabled
network transports blur/inert their controls immediately from the draft, without
pretending unsaved changes have already reached the listener.

Sampling defaults are read from GGUF `general.sampling.*` metadata when available.
Unknown values are not described as model recommendations. Null profile fields
leave native model/runtime inheritance intact; a client request overrides profile
fallbacks. Context allocation is separate from the model's training-context limit.
See [profile semantics](PROFILES.md).
