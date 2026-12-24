# Validation

Checks are run locally unless a GitHub Actions run is explicitly requested.
CI and release workflows use manual dispatch; source checks gate native builds,
and matrix jobs cancel their siblings after a failure.

## Compact interface redesign — 14 November 2026

The shared desktop and remote-chat frontend passed TypeScript, both production
builds, all 435 frontend tests and 4 contrast tests across both themes. Chromium
and WebKit component/browser checks covered page navigation, populated catalogs,
profile dialogs, controls, manual navigation and 16 desktop/mobile chat scenarios.
Native Windows/Linux execution was not part of this appearance-only pass. See
[the interface validation report](reports/2026-11-14-interface-redesign.md) for
scope, fixes and exact verification boundaries.

## Functional application follow-up — 8 November 2026

The follow-up exercised the actual macOS Tauri app, Linux WebKitGTK app and a
browser paired with the Mac's real chat-sharing server. It covered provider and
model controls, profile changes, downloads, settings, native folder dialogs,
LAN key creation/rotation/revocation, chat persistence and device revocation.
Separately, 16 current React hChat/Extensions workflows passed against each OS's
native backend using real Qwen inference, files and MCP servers. Those React
tests rendered in Chrome on Mac; they are not 16 additional Linux GTK runs.
Four final native plugin/compaction/persistence workflows passed on each host.

Actual use found and corrected external hStudio checkpoint reasoning and
summary exhaustion. A bounded, tools-free summary retry preserves both the
conversation and usage accounting without replaying the task. Three opt-in
lifecycle scripts were aligned with inference Stop retaining the control owner.
The inactive sharing dialog now says **Enable chat sharing**.

The final macOS library suite passed **622 tests** with 25 opt-in exclusions;
Linux passed **605** with 26 exclusions. Both hosts passed **349 frontend tests**,
**63 script tests**, TypeScript, production builds, runtime verification and
all-target Clippy with warnings denied. See the
[functional audit](reports/2026-11-08-functional-audit.md) for exact native/browser
boundaries, cleanup and remaining
OS, hardware and release-only cases. No push, release or Actions run was started.

## Auto fitting and provider controls — 8 November 2026

The final complete native suites passed **620 tests on macOS** and **603 on
Linux**, with 25 macOS and 26 Linux opt-in cases excluded from the default
library runs. Both hosts
passed warning-denied Clippy on all targets, **349 frontend tests**, **63 build
script tests**, TypeScript, desktop/remote-chat production builds and bundled
inference-runtime verification. The macOS Tailscale bundle also passed its
manifest check; Linux uses the system daemon and has no bundled Tailscale to
verify. The remaining Vite messages concern chunk size.

Separate real-runtime tests cover Auto context, fixed context, zero GPU layers,
capacity one/two, actual public allocation metadata, cold/warm prompt progress,
manual load/unload, two-model dashboard counters, idle/wake, hot catalog edits,
empty catalogs, LAN/tunnel authentication and headless ownership/restart. Native
GPU checks passed on Metal and Vulkan. All three Vulkan
memory-policy modes generated successfully; Off also overrode an inherited
legacy force-On flag. Qwen 27B + DFlash2 completed real Linux GPU inference.

The Linux dynamic bundle also generated on CPU with its Vulkan dependency made
unavailable in a disposable copy. The standalone-CPU fallback fixture expects
a different, explicit CPU binary layout and is not applicable to this bundle.

Six additional live tests passed on each host: three public catalog/package
tests (including the complete Cloudflare package), official MCP Registry search,
private Node/npm with an actual MCP call, and public web/Exa access. These use
disposable data and do not install integrations into the user's app.

Sixteen browser fixture combinations cover Chromium/WebKit, light/dark,
desktop/mobile, passive panel opening, model controls and stop confirmation,
standalone prompt progress, determinate/indeterminate download progress, scroll
boundaries and immediate remote-chat bootstrap refresh after Start/Stop.
Fixtures simulate the native bridge; native core/process execution is separate.

Independent review and real Linux execution found and corrected asynchronous
unload acknowledgement, shared CPU/Metal memory accounting, queued-load ownership
and nonstream concurrency, Fit Off retry exclusion, CPU Auto with zero layers,
stale external hStudio context, cached prompt-progress accounting, final SSE
events, and multi-resident metric aggregation. Component publication now reuses
verified original archives before rebuilding and recovers interrupted drafts.

The engine is b12167, recipe4, with the documented Vulkan policy backport. No
Windows machine, physical pre-login reboot or intentional OOM was exercised in
this block. Windows checks are static/fixture-based; native module build jobs
were not dispatched. SDK-free source acquisition of the policy requires its
component release to be publicly readable; packaged builds include the module.
No app/component release, push or GitHub Actions run was started.

See the [detailed report](reports/2026-11-08-auto-fit-provider-controls.md),
[runtime policy](RUNTIME_POLICY.md) and [profile semantics](PROFILES.md).

## Per-event streaming budget — 6 November 2026

The follow-up replaces the removed cumulative 2 MiB response cap with an
8 MB (8,000,000-byte) cap on each assembled SSE data event. HTTP chunks and
the total reply are not capped. Both inference and compaction use incremental
decoding, preserving earlier text/usage if a later event in the same network
chunk fails. Multi-line payloads count their joined newlines; incomplete lines
are bounded separately. Non-streaming JSON retains no equivalent byte cap.

The final macOS run passed **582 native library tests**, with 23 opt-in tests
excluded, and warning-denied Clippy on all targets. Added regressions cover
exact boundaries, fragmented UTF-8, CR/LF/CRLF, EOF, multi-line payloads,
heartbeat comments, large coalesced chunks, over-10-MB total streams, reasoning,
structured tool arguments, usage preservation, blocked pending tools and failed
summary checkpoint retention. The independent implementation review found no
material issue. Linux was not tested in this final follow-up; its prior
554-test native result below is not a test of this new decoder.

## Provider completion — 6 November 2026

The ten follow-up improvements passed the complete native library suites on
macOS (**571 passed**) and Linux (**554 passed**), with 23 opt-in tests excluded
from each default run. Separately executed real tests cover CPU/GPU inference,
empty catalogs, request-aware idle release/wake, live catalog changes, gateway
authentication and headless profile control. SmolLM2 confirmed 31/31 layers
offloaded through Metal on macOS and Vulkan on Linux; a generated
40 KiB workload also verified initialization and numerical results without
opening a user's model. The Linux-only separate CPU-runtime fallback passed.

Both hosts passed **335 frontend tests**, **53 build-script tests**, TypeScript,
desktop/remote-chat production builds, runtime/Tailscale manifest checks and
warning-denied Clippy on all targets. The remaining Vite notices concern bundle
size, not failed builds. No release or GitHub Actions run was started.

Twelve public live integration tests passed across the two hosts: catalog
refreshes, real skill/plugin installation, the full Cloudflare package, private
Node/npm with a real MCP call, Registry search and web/Exa. Real hChat on each
host used OpenRouter in isolated fixtures to load a skill,
read a project file, discover/call a local MCP with approval, write the result
and produce the expected final answer. Every request reported usage. A live
three-shard pinned GGUF download passed on both hosts with all hashes checked.

Chromium/WebKit checks covered eight main pages, five profile tabs, memory
preview, theme cancellation, local/remote chat controls, extension lifecycle
and downloads. Linux additionally ran page/profile checks in its actual
WebKitGTK. These UI fixtures simulate the native bridge; real core, headless,
driver, gateway and integration execution was verified separately.

Independent reviews corrected effective-context/device/default mismatches in
the preview and late-log ambiguity in load diagnostics. The full Linux suite
also exposed existing shutdown/restart bugs: remote-chat cancellation now waits
for listener teardown, and owned Unix API/LAN/SSH listeners allow immediate
restart after TCP `TIME_WAIT`, while refusing existing live listeners, including
macOS wildcard overlaps. Deterministic regressions and subsequent full runs
passed; failed pre-fix logs were retained.

The [completion report](reports/2026-11-06-provider-completion.md) maps all ten
points, exact evidence, corrections and remaining limitations. Protection
thresholds/policies and personal services were not changed. No new physical
Windows run, before-login reboot or deliberately out-of-memory load is claimed.

## Provider comparison — 6 November 2026

The review passed 528 native library tests on macOS and 512 on Linux, 308
frontend tests, 53 build-script tests, warning-denied Clippy and both frontend
production builds. Separate real-runtime tests passed on each host for CPU
inference, request-aware idle release/wake, LAN/SSH gateway authentication and
headless control with profile swapping. GPU inference additionally confirmed
31/31 layers offloaded through Metal on macOS and Vulkan on Linux.

Real bounded Qwen main/MTP headers verify structural role detection. The Qwen
27B + DFlash2 files already present on Linux also passed pair preflight and
preset generation without loading their weights. These checks do not establish
full DFlash generation, all GPU/backend combinations or a fresh Windows reboot.

See the [implementation comparison](PROVIDER-COMPARISON.md) and the
[detailed verification report](reports/2026-11-06-provider-audit.md) for findings,
evidence, test setup corrections and remaining limits. No release, privileged
service installation or change to personal connection settings was performed.

## 0.2.4 release review — 4 November 2026

The final local review passed 475 native tests (18 optional tests excluded),
299 frontend tests, 41 build-script tests, Clippy with warnings denied and both
frontend builds. Eight separate real-runtime tests exercised inference, agent
tools, gateways, headless ownership, lazy loading, empty catalogs and catalog/idle
transitions. The pinned live GGUF pause/reopen/resume/SHA-256 test also passed.
The bundled Metal and Tailscale inventories were verified on macOS.

Independent review corrected a cleanup-only download's false disk reservation
and coordinated optional GPU setup with update installation. A release preflight
now checks private update credentials before allocating native builders, while
public repositories and public update feeds remain usable without a token.

Chromium/WebKit checks covered all main pages in dark/light, fixed-width
sidebars, download progress/removal, scrollbar timing and popup occlusion,
optional-acceleration startup/preferences and local/remote hChat selection,
reasoning and send behavior. Browser App tests use a simulated native bridge;
native GPU execution and physical Windows/Linux UI are not claimed by these
checks. Native platform builds and installer checks remain release pipeline gates.

The first release run caught a Windows-only process-wrap 10 API type mismatch
in MCP subprocess creation. The wrapper now uses the existing Windows SDK
dependency's typed `CREATE_NO_WINDOW` flag, preserving Job Object cleanup.
The exact wrapper composition passed a Windows cross-target check before retry.
The subsequent Windows tests identified an open package-inventory handle during
directory publication and CRLF conversion of bundled skill resources. The handle
is now closed before rename; repository text uses LF on all platforms, with pinned
license bytes explicitly exempt. A simulated Windows checkout preserved all six
builtin skill bodies and every pinned license byte. Marketplace and real MCP
lifecycle regressions pass locally before the next native platform run.

Evidence is retained in `artifacts/release-024-*.log` and
`artifacts/release-*-qa.log`, with screenshots alongside the UI fixtures.

## 4 November 2026 audit

The audit covers the catalog and
folder-picker changes, marketplace ordering, resource charts, memory-protection
switch, extension lifecycle and real hChat tool use. No release workflow or
system-service installation was started. Live chat checks used OpenRouter with isolated test data.

### Regressions found and corrected

| Area | Observed problem | Correction and verification |
| --- | --- | --- |
| Search | The MCP Registry's three-character rule also suppressed short searches in unrelated skill/plugin sources. | Apply it only to sources with MCP Registry format; Chromium and WebKit cover short queries and no-result states. |
| Automatic catalog refresh | A newer read could supersede refresh completion without notifying the parent catalog of changed metadata. | Notify on changed read results and re-read after superseded synchronization; verify late responses and parent updates. |
| Model retries | Retrying one source cleared cards already returned successfully by others. | Preserve ready results for the same search context; still clear changed queries and prune disabled/removed sources. |
| Source ordering | Repeated Space/Enter could prematurely drop a keyboard-dragged marketplace. | Ignore repeated pick/drop keys, cancel on resize and scroll keyboard moves into view; retain failed-save rollback. |
| Skill discovery | Directory-entry and global caps silently hid valid installed skills. | Search all installed skills; keep the model-facing initial index at 12 descriptions. A 180-skill/140-unrelated-file fixture covers late entries, load, disable and deletion. |
| Skill metadata | Several hand-written YAML readers disagreed on folded/literal scalars, quoting, comments and delimiters. | One bounded YAML reader serves import, discovery, catalog and presentation metadata; reject ambiguous/unsafe extensions and preserve CRLF instruction bodies. |
| Public plugin setup | Reviewed public connections had no credentials-only editor; required Registry fields could be lost, while unresolved substitutions appeared installable. | Preserve declared fields and expose restricted credential editing. Omitted values retain secrets, explicit clear removes them, unchanged saves preserve OAuth. Changed credentials invalidate the old grant/connection. Reject unsupported substitutions before install. |
| Plugin paths | Package-root working directories could fail to resolve, and raw substitutions could mix `/` with Windows verbatim paths. | Resolve and confine working directories; normalize only substituted Windows path suffixes. Portable cases cover drive/UNC roots, spaces, repeated markers and unchanged URLs. A native filesystem regression is Windows-gated. |
| Remote hStudio compaction | Compaction used estimates even when a verified remote hStudio advertised exact input-token counting. | Use its tokenizer for summary and checkpoint budgets. A reproduced checkpoint estimated at 3,205 tokens but measured at 7,000 is now rejected; a long token-efficient task is retained. Ordinary providers keep the estimate fallback. |
| Completion parsing | JSON responses could accept the first of multiple choices while SSE rejected the same ambiguity. | Both require one choice before executing tools; reported usage remains accounted for. |
| macOS CPU charts | The second process sample could show a false zero before sysinfo's Darwin counter was primed. | Wait for sufficient stable samples on macOS; a real busy child verifies the first meaningful normalized value. Windows/Linux readiness is unchanged. |

Removed obsolete frontend reconstruction of installed catalog IDs; native
installation receipts remain the source of package membership. Updated the
typography document to match the agreed 12 px support text and 11 px secondary
labels, without enlarging those styles. Manuals now describe automatic catalog
updates and public-plugin credential setup.

### Protocol, lifecycle and security checks

Native fixtures exercise real local HTTP and stdio MCP processes, negotiation,
tool pagination/calls, authentication, OAuth callbacks/refresh/revocation,
cancellation and process-tree cleanup. A portable plugin fixture installs a
bundled skill and token-protected MCP connection, configures credentials, discovers
and uses both from the agent, disables/re-enables them, then uninstalls/reinstalls.
Installation itself makes no MCP request. Duplicate installation, changed-package
review and stale authorization are checked.

The credential update API cannot change a reviewed endpoint, command, arguments,
package provenance or enabled state. It accepts only declared environment/header
names and HTTP bearer credentials; arbitrary additions such as `NODE_OPTIONS`
are rejected. Secrets are never returned in public records. Paired remote chat
cannot call this desktop-only update API. Browser tests verify masked empty
fields, preservation/explicit deletion, save failure, cancellation, parent-modal
Back, disabled connections and paused automatic probes while editing.

Live optional fixtures separately installed actual OpenAI/community skills and
portable plugin packages, retained licenses, installed Cloudflare's nine skills
including its 316-reference-file package, and ran a pinned npm MCP server using
the managed private Node/npm runtime. These checks do not sign into external
personal accounts or execute plugin installation hooks.

The YAML decoder is `serde-saphyr` 2.1 with only deserialization enabled. Its Rust
1.89 minimum is compatible with the repository's Rust 1.90 requirement. Parsing
has explicit input, scalar, event/node and depth limits; includes, interpolation,
aliases, anchors, merge keys and custom tags are unavailable. Parser errors do
not include source snippets. See [marketplace limits](MARKETPLACES.md).

### Live hChat and platform boundaries

Live OpenRouter tests use the actual Harness and Integrations components,
native session persistence, AgentManager, tool execution and event stream through
a private loopback test bridge. The bridge substitutes Tauri transport/window
plumbing; the folder-picker fixture returns a known temporary project. It does
not emulate model answers, file writes, package installation or MCP responses.
The MCP fixture is an actual separate local HTTP server. These checks are not a
claim of native-window or mobile-keyboard testing.

The live chat checks completed these workflows:

- A normal external-model turn with local inference stopped.
- Create skill: actual system-skill loading, file creation/readback, reviewed
  `import_skill`, persistence, discovery and loading in a new conversation. The
  new turn returned exactly `HELLO_FROM_AUDIT_SKILL`.
- Create plugin: the Add shortcut opens a focused prefilled draft; the model
  writes a valid local catalog, manifest, MCP recipe and bundled skill. The
  package is then added, reviewed and installed through the real UI. A new chat
  loads its skill, discovers the MCP connection/tools and requests approval for
  the actual call. Its result is exactly `HELLO_FROM_REAL_MCP`. The separate
  server recorded zero calls at installation and one call after approval.
- Manual configuration: add an HTTP MCP connection, complete its handshake,
  disable/re-enable and uninstall it through card menus. Import a manually
  authored skill, verify its folded YAML description, disable/re-enable and
  uninstall it; the source folder is retained.
- Restart the native owner and verify installed skills, connections and chats
  persist. With the rebuilt backend, save a declared header through the
  credentials dialog and authenticate against a real protected MCP endpoint.
  A blank save retains authentication, explicit clearing removes it, and
  re-entering the value restores readiness. Public records never expose the
  value. A plain HTTP 401 is described as requiring authentication, without
  claiming that browser/OAuth sign-in is necessarily the solution.

The model initially produced an invalid skill layout and recovered using the
reported tool errors. An import denied by the test driver remained uninstalled until
subsequent explicit approval. These are recorded model/tool interactions, not
counted as application regressions. Test-driver corrections to selectors,
asynchronous waits and macOS canonical temporary paths are likewise excluded
from the findings above. All completed live turns had no uncaught UI exception.

Chromium and WebKit checks cover progressive results, pagination, stale requests,
pointer/keyboard ordering, picker pending/cancel/failure states, nested modal and
page navigation, square controls, bounded descriptions, light/dark themes and
mobile input size. OS-specific checks were performed on macOS only. Production
monitor/memory modules also compile in isolated Windows/Linux target harnesses
with unrelated GPU adapters stubbed; sandboxed service-helper checks mock OS
registration. Latest Windows/Linux installers, drivers, native window behavior,
clean-machine installation and cold boot were not exercised in this audit.

### Final check results and evidence

| Check | Result |
| --- | --- |
| TypeScript | Passed |
| Frontend unit tests | 288 passed across 42 files |
| Native library tests | 445 passed, 18 optional fixtures ignored in the default run |
| Clippy, library and test targets with warnings denied | Passed |
| Desktop and separate browser-chat production bundles | Passed |
| Bundled inference/lifecycle suite | 8 actual-runtime tests passed: gateway, headless owner, serving/stop, idle sleep during work, CPU agent, empty catalog and live catalog updates |
| Node packaging/theme/environment/updater checks | 21 passed |
| Composite Action metadata and its Ruby regression tests | Passed; 2 tests, 5 assertions |
| App version consistency and bundled runtime inventories | Passed; llama.cpp b11889 and Tailscale 1.104.4 on macOS arm64 |
| Browser audits | Passed in Chromium and WebKit; native-backed manual/credentials and live-model workflows additionally passed in Chromium |

Ignored native fixtures are not included in the passing default-suite count.
Applicable inference, pinned npm and public-package fixtures were run explicitly
and separately; native Windows-only/service-installation fixtures remain outside
this Mac-only audit. Production bundling still emits Vite's advisory for chunks
over 500 kB; this is not a build failure. Installer signing and new native release
artifacts were intentionally not invoked.

Local evidence is under the ignored `artifacts/` directory:
`audit-native-full-final.log`, `audit-clippy-latest.log`,
`audit-frontend-tests-final.log`, `audit-build-final.log`,
`audit-runtime-final.log`, `audit-script-tests.log`,
`audit-hchat-followup.log`, `audit-real-plugin.log`,
`audit-plugin-install-use.log`, `audit-manual-ui.log`,
`audit-credentials-native-ui.log`, `ui-audit-regressions.log`,
`ui-audit-credentials.log`, `ui-audit-suite-more.log`,
`audit-public-packages-live-final.log`, `audit-cloudflare-live.log`,
`audit-mcp-private-node-live.log`, `audit-plugin-windows-paths.log`,
`audit-remote-compaction-before.log` and `audit-remote-compaction-after.log`.
The before-compaction log intentionally records the reproduced regression;
corrected/final runs are named separately. Temporary providers, test bridges,
MCP servers and the copied connection credentials are removed after the audit.

## Inference selector and control-style follow-up

The subsequent device-selector change passes 288 frontend and 446 native library
tests, TypeScript, Clippy and both production UI builds. The real headless fixture
also requests `runtime_devices` from the owner and verifies settings and unloaded
models remain unchanged before ordinary inference/model-switch tests. Enumeration
parsing rejects driver diagnostics instead of presenting them as devices.

Chromium/WebKit checks cover All/Auto/custom layer values (including zero), profile
inheritance, detected device IDs, CPU only, retained unavailable IDs, shared probes
and stale-result rejection after a runtime configuration change. Actual Settings
save paths are exercised with the native bridge mocked. Dark/light screenshots,
in-place focus rings, mobile input sizes, reduced motion and inset item rules are
checked separately; section/header and sidebar boundaries remain intact. These
browser checks do not claim native Windows/Linux execution or performance tests.
Evidence: `artifacts/inference-{app-ui,controls-ui,device-race,device-headless}.log`,
`inference-final-{check,tests,native,clippy,build}.log`. Backend research and its
primary references are in [GPU compatibility](GPU_COMPATIBILITY.md).

## Prebuilt runtime acquisition and backend policy follow-up

Ordinary `npm start` now obtains exact upstream packages from
`runtime.assets.lock.json`, with pinned engine identity, archive size and SHA-256.
It does not compile llama.cpp or require a Vulkan/CUDA inference SDK. The native
Rust app and its OS webview prerequisites are still development requirements.
Explicit `--build-runtime` retains the separately documented compiler path.
Source and release preparation use CPU/Vulkan on Windows/Linux and CPU/Metal on
macOS. Optional CUDA, HIP and SYCL components are prepared separately after an
explicit action in the desktop app; they are not included in the baseline.

The isolated macOS acquisition/probe and the real router smoke protocol were
exercised locally. The latter listed an unloaded preset without waking it,
generated eight CPU tokens through the router, and verified the worker's
512-token context metadata. PE parser fixtures cover x64 imports, other
architectures, truncation and invalid import addresses. Windows archive assembly
also compared shared CPU/Vulkan core files for ABI collisions. These are not
Windows/Linux GPU execution or performance measurements.

Independent native-policy review checked that enumeration opens no model, Auto
is written into the preset's global defaults rather than a router CLI override,
and explicit profile settings retain precedence during catalog updates. It
found and corrected an acquisition/native compatibility mismatch: acquisition
must require a CUDA variant to support the entire detected GPU group, not just
one device, before selecting that variant alone. Process-wide tuning flags are
documented as inherited startup options rather than per-request switches.

The manual-only `runtime-compatibility.yml` workflow runs source tests first,
then a fail-fast Windows/Linux matrix without installing an inference SDK or
building Rust. Its CPU/Vulkan-only plan avoids unused CUDA downloads. It checks
manifest integrity, PE/ELF imports, version/device enumeration, lazy router
loading, actual CPU inference and context metadata using the pinned 105 MB
fixture. A configured workflow is not a completed platform test; record its run
before claiming native results. It cannot certify GPU drivers, clean-machine
installers or CUDA/HIP/SYCL model correctness.


### Completed checks for dynamic backend selection

The manual compatibility run
passed all five jobs. No release was created.
Windows/Linux jobs acquired pinned binaries rather than compiling llama.cpp;
they installed no inference SDK. Hosted images still contain their normal system
and development libraries, so these are not clean-machine GUI installation tests.

Local checks passed: 295 frontend tests, 455 native tests (18 opt-in cases
excluded), 40 build-script tests, TypeScript, Clippy and desktop/browser builds.
Six separate real-runtime tests exercised the official macOS package: inference,
headless control, profile switching, idle sleep during active generation, LAN
and private-tunnel API behavior, empty catalogs and lazy model loading. Settings
and model state were unchanged by device enumeration. The source launcher also
completed runtime preparation/verification through its `--help` path.

| Native CI check | Result |
| --- | --- |
| Windows CPU/Vulkan baseline | Integrity and PE dependencies, version/device enumeration, unloaded router catalog, real CPU generation and context metadata passed |
| Linux CPU/Vulkan baseline | Integrity and ELF dependencies, version/device enumeration, unloaded router catalog, real CPU generation and context metadata passed |

The same historical run tested payloads containing every optional backend.
That distribution design was discarded because of its size; the corresponding
packaging jobs and NSIS hook have been removed. It does not describe current
installer contents or sizes. CUDA, HIP and SYCL hardware kernels, throughput,
real GPU memory fitting and native Windows/Linux GUI behavior were not certified
by CPU-hosted runners.

The checks found and corrected a Windows PowerShell 5/7 module-path collision
that broke signature checking and could also hide CIM GPU detection. Child
PowerShell environments are isolated and Microsoft signatures remain mandatory.
Pinned license files preserve their exact bytes across Windows checkouts.
Temporary diagnostic workflows were removed after diagnosis.

Linux ELF inspection identified the prebuilt core's OpenMP and OpenSSL 3 runtime
dependencies. The Debian package now declares `libgomp1` and
`libssl3t64 | libssl3`, in addition to its desktop dependencies. AppImages bundle
the portable dependencies while leaving graphics drivers/optional ROCm runtime
libraries on the host. Before-login providers use the same verified private
component cache. App updates keep optional components separate from bundled
resources and accept them only when their base runtime matches the new build.

## Optional GPU setup and startup prompt

The baseline remains usable without optional setup. The desktop checks driver
and hardware evidence without loading a model. A compatible optional component
can be prepared from Provider defaults or the startup modal. Downloads start
only after an explicit click. Ignore dismisses the offer for that launch;
Don't ask again is persisted separately from pending provider settings.

Chromium and WebKit fixtures cover the startup preference-read gate, deferred
modal priority, StrictMode request coalescing, Ignore across polling/focus,
persisted suppression with manual Settings access, stale status responses,
preference-write failure and independence from Settings drafts. Component checks
cover dark/light/narrow layouts, reduced motion, download progress, cancellation,
background operation, retry and explicit restart confirmation.

Source preparation checks cover the baseline on all supported target plans and
atomic reduction of previously expanded runtime resources. An isolated macOS
baseline acquisition succeeded without an inference SDK. No optional GPU package
was installed into the user's runtime or data during these checks. Physical
Windows/Linux GPU installation remains unverified on this Mac.

Local results: 298 frontend tests, 466 native tests (18 opt-in tests excluded),
35 build-script tests and eight separate real-runtime tests passed. The latter
exercise inference, agent tool use, authenticated gateways, headless ownership,
empty catalogs, lazy loading and idle/catalog transitions with isolated data.
The actual hardware/library helper also typechecks for Windows x64 and Linux
x64 using isolated app-boundary stubs; that verifies platform API types rather
than a complete cross-built app or physical GPU behavior.
The native extractor also successfully processed the actual pinned Windows/Linux
CPU and Vulkan archives, including Linux library aliases; no GPU module was
loaded by these archive-only checks.

Evidence: `artifacts/acceleration-{hook,actual-app}-qa.log`,
`acceleration-final-{frontend,native,scripts,real-runtime,clippy,build}.log`, and
`acceleration-host-crosscheck-{windows,linux}.log`.

## Shared application

Download-history removal has native coverage for partial/quarantine cleanup and
actual file-count progress, preservation of published models and receipts,
cross-process locks, shared partials, replacement links, active/finishing workers,
journal-write failure and restoration after interrupted cleanup. A removed retry
cannot recreate its old queue record. Chromium/WebKit checks cover terminal
remove controls, same-card progress, disabled controls during cleanup, retained
entries after errors, completed bars and plugin/skill history dismissal.
Evidence: `artifacts/download-removal-{native-tests,frontend-tests,ui-qa,clippy,build}.log`.

Scrollbar activity checks in Chromium and WebKit cover immediate reveal,
one-second idle delay followed by a fade, hover retention and 50% thumb expansion,
timer reset during repeated scrolling, drag continuation beyond the viewport,
horizontal scrolling and textareas. Downloads retain their own interactive
scrollbar while the background sidebar cannot paint or receive scrollbar input
through the popup. Its uncovered portion stays visible and interactive while
scrolling; overlapping a popup does not suppress the entire local track.
Existing scroll-edge/color checks also pass in both engines.
Evidence: `artifacts/scrollbar-activity-qa.log`,
`scrollbar-fade-regression-qa.log`, `scrollbar-activity-{tests,build}.log`.

- `npm test` covers context accounting, conversation traces, tool rendering,
  model selection, remote-chat transport, memory estimates, connection exports,
  updater policy and manual links.
- `npm run build` builds the desktop UI and the separate browser-chat bundle.
- `cargo test --lib` covers native state, settings, GGUF metadata, downloads,
  model lifecycle, chat/tool policy, compaction, transport security and services.
- `cargo clippy --lib --tests -- -D warnings` checks the Rust core and fixtures.
- `npm run test:runtime` runs actual bundled inference, headless lifecycle,
  model switching, idle timeout during generation, LAN authentication and key
  rotation, SSH endpoint isolation and a real agent turn. It uses an isolated
  tiny-model fixture rather than the user's model catalog.

These fixtures do not install services, alter network configuration or change
normal app data. Optional public-web tests, native service installation tests
and release signing checks require their documented explicit test environment.
A passing CPU fixture does not certify GPU drivers or a particular large model.

## Automatic checks and resource charts

Memory protection tests cover persistence and effective RAM/VRAM budgets for
Off, Relaxed, Balanced, Strict and Custom, including actual zero reserves in
Relaxed, stored Custom values ignored by presets, small-memory caps, and
shared-memory attribution. Compatibility checks import existing file settings
without allowing an older owner to acknowledge an unsupported mode.
Real-runtime fixtures exercise disabled protection with otherwise impossible
stored reserves, and apply profile changes through the active owner's settings
transaction. Frontend checks cover the mode selector, read-only preset budgets,
Custom controls, retained values and per-profile mutation restrictions.


Catalog metadata recovery is exercised in Chromium and WebKit, including a
transient detail-read failure recovering without a Retry button or package
installation. Native freshness/backoff and cancellation fixtures retain the
previous cache, deduplicate concurrent checks and allow closing settings during
read-only work. Update checks share one request across the rail and Settings,
reuse their check interval and never begin a download automatically.

Shared Add menus are checked for per-section actions, matching dimensions,
viewport-edge placement, keyboard navigation and focus restoration. Cancelling
a custom connection/import or failing its save preserves the selected filter;
only a durable creation selects Custom. The asynchronous folder picker keeps its originating menu item or button
visible, disabled, and labelled “Select folder(s)…”. Long skill/plugin content is bounded and scrollable in
both details and installation review. Source drag and keyboard reordering
persist per content type, apply to browsing/search including Hugging Face, and
reject stale source membership. Model source identity survives queue resume and
validated receipt scanning without network-based sorting.

Resource fixtures cover overlapping process roots, Linux thread exclusion, PID
reuse, CPU warm-up/normalization, unknown/overlapping chart values and unified
memory. Native process accounting runs on macOS; real monitor and accounting
code also pass isolated Windows/Linux target compilation with the unchanged GPU
collector stubbed. These target checks do not claim native execution on those
OSes. Resource legends and square controls are visually checked in Chromium and
WebKit in Light/Dark, including mobile input size and retained sidebar borders.

## Catalog workspace and system skills

The unified Models and Plugins/Skills workspaces are exercised in Chromium and
WebKit, including light/dark themes, fixed sidebar widths at different window
sizes, global sidebar controls, page/chat/sidebar navigation, delayed catalog scroll
restoration and a first-message callback arriving after leaving Chat. Navigation
does not invoke inference, model configuration or provider startup. The Downloads
popover opens for new work and stays closed after dismissal during progress updates.

Model settings and optional variant creation keep Models visible on cancel,
save failure, a pending save and success. Opening and closing
GGUF/plugin/skill dialogs never adds a Back/Forward destination. A plugin's
included skill opens directly over the same catalog, with a local modal back
button restoring its parent plugin. These flows are exercised in Chromium and
WebKit against the application, including creation failures and deferred saves.

Extension creation shortcuts open a fresh, focused chat draft without creating
an inference request or starting the provider. Browser checks cover both Create
actions, preserved drafts under React StrictMode, hidden Add placeholders and
keyboard selection. Connection cards open informational public details or custom
configuration, with modal-local back navigation and preserved sign-in context.
The Create plugin system skill's documented local recipe is refreshed and
installed in a native fixture without executing commands or adding MCP processes.

The Extensions and hChat sidebar checks cover matching row dimensions, project
groups, desktop/mobile layouts, compact two-column cards, disabled markers,
all-source search and filter restoration. A transfer recorded before the panel
mounts remains visible, including an indeterminate meter until it completes.

Shared catalog controls are checked in Chromium/WebKit for square triggers,
menu placement at window edges, keyboard access to disabled-item explanations,
focus restoration and row/action event isolation. Settings stay open during folder
and marketplace mutations. Automatic model discovery tests cover overlapping
requests, changed directories, and off/on transitions rejecting stale results.
API access contains the connection guides without a sidebar or duplicate
version footer; per-model settings and optional variants are managed in Models.

Marketplace fixtures cover persistent source settings, source removal retaining
installed items, commit/revision-bound installation review, changed local packages,
archive/path limits and model download prerequisites. Optional live fixtures fetched
the actual OpenAI skills/plugins and community catalogs and installed isolated
skill packages and portable MCP configuration, preserving license notices. They
did not connect user accounts or execute package scripts.

A selected-package live fixture installed the actual Cloudflare plugin, including
its 316-file reference skill, nine skills in total and its MCP configuration. It
checked display metadata, a real PNG icon, Markdown details and group off/on state
against agent discovery while retaining files. Figma presentation was checked
against its actual `agents/openai.yaml`. Catalog listings omit instruction bodies;
details are read separately. Isolated OAuth fixtures verify that off/on and editor
saves preserve completed grants while invalidating old callbacks; changing a
destination or credentials still revokes the previous grant.

Portable root `plugin.json`/`mcp.json` fixtures exercise inline OpenAI overlay
precedence and declared skill/connection/app summaries. Receipt-backed uninstall
tests retain independently replaced skills, remove owned components and private
references, and remain usable after removing a catalog source. New commands are
denied to paired remote-chat clients, including Full access clients.

Workflow identity fixtures run a model-to-MCP loop and record host-resolved names
and icons before work/approval. They reject model-supplied presentation fields,
cap deduplicated icon storage, preserve completed history and verify that neither
model requests nor token estimates include UI presentation metadata.

Provider health fixtures distinguish initial gateway/connection failures from
persistent startup failures, failures after readiness and late probes belonging
to a replaced process. Startup does not create a misleading 502/503 notice.

Chat attachment fixtures cover private storage, chat ownership, deletion,
and compatibility with historical generated images. Paired HTTP tests verify
authentication and safe download headers. Skill imports and installations
bind approval to reviewed content and remain desktop-only administrative operations.

Custom GGUF files use the persistent download queue, resume path and SHA checks.
Native tests and a real pinned download exercised checked partial handles,
no-overwrite behavior and redownload. Symlink/hardlink tests preserve unrelated
sentinel files; Windows handle helpers were cross-compiled separately. Full Windows
and Linux native app behavior was not exercised for this change. Shared Rust/browser tests do not substitute for those native runs.

## Startup and access checks

`boot_diagnostics.rs` tests actual resource access, storage write probes,
profile-specific model checks, bounded project metadata reads, FileVault output,
Linux encryption evidence and mount-unit dependencies. Generic missing files
are not described as confirmed encryption failures. A missing individual model
must not block other models or external chat.

The Linux privileged helper has sandbox scenarios for registration, quoting,
permissions, partial failures, rollback, removal, mount paths and malformed
requests. Native Linux packaging checks also exercise the real systemd/PolicyKit
registration, empty-catalog inference lifecycle, failed-unit repair and removal,
using isolated data and refusing existing provider registrations. The macOS
helper has sandbox setup/cleanup scenarios, including private log
ownership, repair of root-owned logs, rollback, and rejection of links or foreign
owners. Native launchd checks cover runtime staging, path validation and
cancellation. macOS release jobs additionally exercise the actual system-domain
installer against the signed app bundle, and refuse to replace any existing
provider registration. The unprivileged sandbox checks do not modify the host's
native registrations.

Read-only startup checks covered macOS and Linux. The Linux check verified
provider availability, API responses and access to configured model files.
These checks do not establish cold-boot behavior for a newly compiled app.

## Browser verification

The startup-limit card and unavailable-chat page were exercised in Chrome and
WebKit at desktop and mobile widths. Cases cover absent cards when no issue is
reported, the action below the startup switch, long resource paths, text wrapping,
viewport width and centered unavailable content. Browser fixtures mock native
commands and HTTP bootstrap responses; they do not certify native installers or
mobile hardware keyboards.

## Windows verification

Windows startup identity must be checked under the actual worker token, not
inferred from installer success or a task's configured run level. The native
isolated probes exercised ordinary home/Desktop/Documents access, child
PowerShell, HTTPS, loopback and LAN binding with the expected user SID in session
0. A separate privilege-reduced probe confirmed that the child is not an
administrator. Test tasks, markers, child processes and protected staging were
removed after the probes.

The production MSVC build and SCM fixture also passed with that account. A
subsequent read-only `Get-LocalUser -SID` check identified its `PrincipalSource`
as `MicrosoftAccount`; its SID matches both recorded Agent identities. These
tests therefore cover a Microsoft-account-connected local SAM user, not only
an unconnected local account:

- The actual worker ran in session 0 with the expected user SID and a
  non-administrator token. A child PowerShell authenticated its private control
  pipe and matched the worker's PID and identity.
- Real Vulkan inference generated a response. Windows attributed dedicated VRAM
  usage to the model process tree.
- Agent file writing, reading and terminal execution worked in a selected
  project. A separate turn without a project used the installing user's home.
- An Administrators-owned credential store with explicit user-SID permissions
  remained readable and writable by the normal-user worker.
- Automatic/manual startup settings, repeated Start/Stop, voluntary Stop staying
  stopped past the recovery delay, and removal passed. Model/data contents and
  ACLs remained unchanged; temporary native registrations were removed.

A full restart before login, domain configurations, EFS and
Windows-authenticated network shares require dedicated target-machine evidence.
Entra-only startup is detected as unsupported. Tailscale was not installed on
the Windows fixture host, so its live daemon integration was not exercised there.
Ordinary HTTPS success does not prove access to credential-bound resources.

## Security boundaries

Remote chat accepts only its chat command allowlist, validates its peer network,
Host and Origin, and uses route-bound HttpOnly/SameSite cookies. Projects can be
changed only on the desktop. Inference gateways never forward administration or
the private control protocol. Named pipes reject remote clients and authenticate
both ends against the expected Windows user.

External-provider credentials are retained only on the same origin. Changing a
scheme, host or port clears omitted secrets before any metadata request. A
native HTTP regression verifies that the new origin receives neither the old
API key nor old custom headers. Metadata and inference clients reject redirects.

Chat rendering escapes raw HTML; structured tool calls are validated before
execution. Text that resembles a tool call never becomes a command. Full access
changes app approvals and does not bypass operating-system permissions.

## Chat integrations

The MCP fixtures cover stdio and Streamable HTTP initialization, pagination,
bounded JSON/SSE messages, cancellation, child-process cleanup, OAuth discovery
and refresh, credential redaction and connection revision checks. A pending
approval cannot authorize a replacement destination. Remote chat clients cannot
change connections, install integrations or import/remove skill packages.

An isolated OAuth server exercises the actual browser callback protocol,
including rejected state/issuer values, persisted credentials, refresh after
restart and callbacks invalidated by removal or configuration changes. This
does not certify a third-party account's consent screen or registration policy.

The optional `integration_install::npx_live_tests` download a pinned private
Node.js runtime and a reviewed memory-server package into a disposable fixture.
The generic `npx` path was exercised on macOS. Its Windows and Linux behavior has
not been exercised natively in this change.

The Extensions workspace was checked in Chromium and WebKit, in both themes and at
narrow desktop widths. The checks include secret-safe edit forms, explicit
command/install approval, skill import/removal, browser sign-in status updates,
registry pagination and setup requests resolved from cached metadata. As with
the other browser fixtures, these UI checks mock native commands. Rejected
authentication checks immediately expose sign-in without duplicating a saved
connection on retry. A separate App fixture checks setup requests outside Chat,
the unsaved-Settings navigation guard and listener cleanup under React StrictMode.

Marketplace reorder regression checks use actual pointer motion/capture in Chromium
and WebKit instead of synthetic HTML drag/drop events. They cover keyboard drop,
Escape cancellation, background metadata completing after a reorder, and persisted
source order. Model-folder rows keep one-line ellipsized paths with the remove
control aligned to the right. Native multi-folder picking uses the callback API.
Progressive catalog tests hold one source pending while another completes, verify
immediate results, then reject the slow source without removing ready cards.

## Streaming follow and notification alignment (2026-11-14)

Actual Harness browser fixtures reproduce the small-upward-scroll snapback in
both Chromium and WebKit, with short and virtualized conversations. The corrected
shared follow mode was checked with 24px upward wheel input, continued streaming,
manual return and measured direct end jumps, cancellation by user input, PageUp,
reasoning/disclosure growth, sidebar and viewport resizing, history restoration,
and dragging the custom scrollbar. Four virtualization-threshold transitions and
eight desktop/mobile/theme resize cases also pass. Touch intent is exercised
with Chromium touch input via CDP and DOM touch sequences in WebKit; these checks
do not claim physical iPhone swipe coverage.

Provider control buttons retain their shared icon size and outer padding while
using a compact icon-label gap. The rendered control panel passes 64 combinations
of browser, theme, width and provider state, plus busy and Stop-confirmation flows.
Toast fixtures cover desktop and shared-chat markup: 192 rendered notices across
both browsers, 320/390/1280px viewports, both themes and 100%/200% text sizes.
First-line text and both icon centres align; long messages stay within four lines,
and dismissal and reduced motion remain functional. These UI fixtures mock native
commands; no provider process or saved chat is changed by them.

The frontend suite passes 487 tests. Type checking and both desktop and shared-chat
production builds pass. The selected loading indicator is the shared neutral 3×3
block matrix, with its existing context-specific sizes retained.
Its rendered geometry, animation and reduced-motion fallback pass in 15 contexts
across Chromium/WebKit, both themes and pixel densities 1×/2×. Sizes from 8 to
24px remain centred without layout shifts; busy primary buttons retain their
contrasting foreground. Provider play/stop glyphs compensate only their own
leading blank canvas, aligning their painted insets with the text's opposite edge.

### Streaming return-to-end recovery

Long-history stress reproduced blank viewports during native smooth end jumps.
TanStack suspended some intermediate measurements while React could defer the
visible range. End jumps now use one explicit reading/following/jumping owner,
direct positioning and measured settling. Layout notifications cannot relinquish
follow. Visible ranges commit synchronously, and resizing remeasures the mounted
rows after clearing estimates. Historical-position restoration survives StrictMode
replay and remains cancellable by user input.

Wheel and touch intent are captured before native scrolling without preventing
the browser's default action. An input that targets the current end retains that
intent if another chunk arrives before the scroll notification. Nested code/tool
scrollers, pinch gestures and interactive keyboard controls are kept separate.
Custom-scrollbar drags use the current content range as it grows or shrinks;
keyboard End and explicit no-op end input can also resume following.

Independent checks include 20 StrictMode scenarios, actual wheel returns in both
engines, 60/320-turn histories with soft-wrap estimate errors, large code/tables,
reasoning/tool disclosures, image layout transitions, resize races and history
restoration. The before/after virtual-jump probe sampled 1,203 frames after the
fix without a blank viewport, while keeping at most 12 virtual rows mounted.
A separate uninstrumented Harness run passed 40 live return checks over short and
240-turn chats, including held/released scrollbar drags during 33ms updates.
Four additional real-scrollbar cases cover growing/shrinking ranges in both axes
and engines. No native provider, model or saved user conversation is changed by
these fixtures. Evidence is grouped under `artifacts/chat-scroll-recovery/`.

## Implicit model settings and stable chat selection — 2026-11-15

The owner creates and persists one default configuration for each complete primary
model or verified image bundle. Tests cover idempotence, promotion without changing
existing IDs/aliases/overrides, no recreation of removed variants, and verified
auxiliary bindings deferred while their model is busy. Source-folder provenance
covers symlink imports, folder removal, unavailable mounts and re-adding the same
files. A 5,000-configuration save/load crosses the previous 2 MiB settings limit.

Preference and single-model edit intents are exercised against concurrent
configuration updates. Image removal covers active-use exclusion, staging,
failed settings commits, rollback and successful package deletion. Auxiliary
removal preserves the primary model's identity and unrelated settings.

The gateway tests public/private catalog isolation, unavailable files, ambiguous
or missing model IDs, forged internal authentication, header stripping through
LAN forwarding, image generation/editing, and alias reuse. Initial listeners are
fail-closed. Name and API-visibility edits prepare both catalogs without pausing
admission, then publish them atomically; paused-builder, failed-build and stale-
publication tests keep existing and subsequent hChat requests usable. Active
image jobs likewise continue through name/visibility edits while API-name/model
association edits remain blocked until the job finishes. Stable chat bindings are recorded separately without rewriting a
background owner's conversation history.

A real bundled llama.cpp workflow uses a copied SmolLM2-135M model and isolated
CPU-only data. Discovery and chat selection leave weights unloaded. Public
inference succeeds; turning off API access retains the loaded model and engine
PID; private hChat inference still succeeds. Alias rename preserves selection and
inference, and deleting an unloaded variant retains the shared weights and owner.

Chromium and WebKit checks cover light/dark editors, defaults and variants, narrow
validation popovers, first-message chat creation, private text/image selection,
reasoning, alias rename/reuse, and internal/external switching. App-level checks
exercise variant creation/deletion, shared settings entry points, keyboard event
isolation and the single-page API access layout. Navigation triggers no loads.

Validation includes TypeScript, the frontend suite, desktop and shared-chat
production builds, production Rust checking and the native regression suite with
`--test-threads=2`. Native runtime execution in this pass is on macOS; Windows and
Linux paths were reviewed but were not executed on those systems. GPU-dependent
and other environment-specific ignored tests are not reported as executed.

Final native results: **774 library tests passed**, 35 environment-dependent tests
ignored by the default suite; **five additional real-runtime tests passed** using
the installed tiny text model and isolated data. Those native tests also cover
memory presets, hot policy changes, actual request/idle behavior and coordinated
model/dependency deletion.

Private-model telemetry is read from the owner's captured native backend;
public model metadata remains filtered. Real tests verify Home's loaded state,
effective context, token/processing metrics, active slots and busy aliases for
private inference, including the before-login snapshot RPC. The snapshot continues
to publish only the public endpoint.

## Model cards, variants and Info (2026-11-16)

Installed text/image cards now open their shared settings editor. Variants live
in a recursive action submenu, with creation last, rather than inside cards.
Information for auxiliary/unidentified files remains available without creating
an inference configuration. Model metadata is shared with the final Info tab.

Final checks: **506 frontend tests passed**; TypeScript and both desktop/shared-
chat production builds passed. Two native Rust context-menu tests passed on
macOS, including the item budget needed by 512 variants plus menu actions.

Isolated Chromium and WebKit workflows exercised default/variant/image editor
routing, opening the same editor from hChat, Info metadata and capabilities,
variant creation restrictions, saved variants for incomplete/unknown files,
keyboard and right-click fallback menus, closing via repeated trigger clicks
and external scrolling, and the App's cancellation/permanent-deletion handlers.
The macOS bridge payload retained recursive submenus and selected stable IDs;
this was a payload check, not a visual native-menu test on every OS.

Dark/light layouts at 760px and Info at desktop width were inspected without
overflow or page errors. Test data and API stubs were isolated from personal
models and services. Browser processes and the temporary Vite server were closed.
Windows/Linux menu adapters are covered by existing adapter tests; those native
systems were not available for execution in this pass.

## Home workspace, sidebar previews and card menus (2026-11-16)

Home now groups Overview and API access. API access retains its internal route
and navigation history, while the main rail highlights Home and remembers its
last visited child. Start page, guide links and in-app shortcuts retain access
to both destinations. The workspace owns one scroll area and version footer.

With sidebars closed, rail buttons show slightly translucent sidebar previews.
A 4 px inset clips the top/left/bottom surface without moving text or the right
edge from the docked sidebar's coordinates. Entry/exit reuse the sidebar's 180 ms
motion and 120 ms fade; changing the hovered root preserves the open host rather
than restarting entry. Page navigation keeps the preview open while hovered;
dialog backdrops cover the preview and end its hover even with a stationary
pointer. Desktop dialogs share the app overlay context outside page animations;
remote-chat dialogs retain their mobile layout context.
Docking the same root replaces the preview without replaying an opening motion.

Hover reads sidebar indexes only; it does not mount the destination workspace,
start the provider, load a model or send a message. Settings and manual searches
share the workspace search logic. Preview selections honor the unsaved-settings
guard. Escape restores rail focus without reopening the preview, and repeated
dismissal events do not cancel exit cleanup. Mouse departure still closes a
clicked row or search input; keyboard navigation retains a focused preview.
Dialogs opened from a preview return focus to its stable rail control if the
originating row has disappeared, without reopening the preview. Invalid settings
discard a deferred preview intent so a subsequent model/extension selection is
not overwritten by an older destination.

Models, skills and plugins share borderless card/secondary-action hover states.
hChat's repeated dots clicks toggle the same menu, including chats present both
inside a project and in Recents. Trigger anchoring, focus return, external scroll
and right-click fallback paths were exercised with isolated fixtures.

Final checks: **512 frontend tests passed**, TypeScript and desktop/shared-chat
production builds passed. Chromium and WebKit exercised both Home subpages,
history, startup to API access, wide/narrow layouts, dark/light presentation,
all rail previews, rapid hover with pending reads, model/extension/chat routing,
keyboard dismissal and the settings save/discard guard. The present rows match
their docked counterparts in typography, padding, borders, heights and text
coordinates, before and after lazy workspace CSS loads. Slow read checks retain
results outside hover and do not duplicate requests while a read is pending.
No provider start, model
load or chat-send operation occurred from hover. Native Windows/Linux execution
was not part of this frontend pass; backend behavior was not changed.

## Template metadata and live propagation (2026-11-16)

Reasoning domains are extracted at their actual statement position, retaining
verified literal normalizations and equivalent branch provenance. Arbitrary
rewrites, conflicting branches, escaped/invalid labels and dynamic domains remain
unknown. Analysis has bounded depth/state/work, and raw/comment parsing cannot
turn example text into capabilities. No model-name recognition was introduced.

Compared the production extractor before/after on 74 bundled upstream llama.cpp
templates plus the actual Linux GGUF template. Only the affected template changed:
its explicit canonical domain now yields low/medium/xhigh, with xhigh as default;
reasoning, thinking-toggle and tool-call flags are preserved. The final production
parser module also passed all 18 tests in an isolated Rust harness on Linux. The
running Linux app, model and conversation were not stopped or reconfigured.

The integrated scan regression replaces a GGUF header at the same path while an
SSE response is active. New effort levels, context and sampling defaults reach
both public/private API views without changing saved profile overrides, settings,
models.ini or the active response. Publication blocked by a transaction is retried
on the next scan, including when the fresh library fingerprint is unchanged.

External-model tests cover the refresh TTL/coalescing, context overrides, effort,
vision/tools updates, transient failures, identity-only fallback, authoritative
unknown/false fields, concurrent connection edits/deletion, exact model matching,
credentials, redirects and TLS. Isolated Chromium/WebKit workflows confirm levels
appear in local and external hChat selectors and the model fallback selector,
context/modalities update, hidden tabs skip refresh, focus resumes refresh and a
temporary outage preserves usable data. These UI tests load no models and send
no inference requests. Test browser processes and the temporary server are closed.

Final checks: **793 native Rust tests passed**, 35 environment-dependent tests
ignored; production Rust checking, TypeScript, **512 frontend tests**, and both
desktop/shared-chat frontend builds passed. Linux validation in this pass covers
the extracted header/template and an isolated production-parser harness. Windows native execution
was not available; the changed metadata/parser paths contain no platform-specific
branches. The temporary Linux harness was removed after the checks.


## Floating sidebar navigation retention — 2026-11-16

The active rail trigger and preview track pointer presence independently of
keyboard focus. A blur caused by navigation, lazy manual loading or chat-composer
focus must not dismiss an otherwise hovered preview. Genuine pointer departure,
outside clicks, Escape, window blur and dialog overlays retain their dismissal
behavior. An explicit sidebar toggle still performs the docking handoff.

Chromium and WebKit exercised the actual App: Extensions → hovered Home → main
Home button, repeated Overview/API access selections in the preview, delayed
programmatic focus, and selection of a lazily loaded manual chapter. The open
preview host remained mounted throughout navigation. Additional checks covered
real pointer exit, outside clicks, Escape, keyboard opening, explicit docking,
and a dialog opened from the preview: the dialog covered/dismissed it and did not
allow it to reopen beneath the backdrop. TypeScript and 513 frontend tests passed.

## Image generation from text chats — 2026-11-16

The bundled Image generation skill uses private per-owner configuration: a
stable installed image configuration ID or an explicitly configured remote
OpenAI-compatible image endpoint. The model receives neither endpoint credentials
nor image base64 results. Generation results use the existing chat artifact
store and render as attachments even if the text model omits a Markdown link.

Checks performed:

- The real text-agent HTTP/tool loop generates a remote image, saves its artifact
  and sends only metadata into the continuing text request. Local generation
  exercises the same loop with an isolated native image-process fixture and a
  private image configuration. Verified external hStudio text targets are covered.
- The actual HTTP gateway admission and native model-control protocols are
  exercised through controlled services: a finished text stream releases its
  slot, idle text models unload, image work reserves the provider, and the next
  text request autoloads. Active/deferred peers and unknown activity are never
  treated as evictable. An unload acknowledgement alone does not prove release.
- Skill/global tool switches and Internet permission gate tool availability.
  Remote approval denial, cancellation and an endpoint change while approval
  is pending never send the generation request. Approval uses one atomic
  redacted/private configuration snapshot. Expected cancellation while memory
  reclamation settles does not emit a misleading fallback warning.
- Remote tests cover optional model IDs and custom endpoint paths, authenticated
  requests, signed public HTTPS result downloads without credential forwarding,
  redirects, private-address refusal, malformed/error/oversized responses,
  cancellation, private configuration files and replaced endpoint keys.
- UI checks use the actual settings component in Chromium and WebKit, dark and
  light: local availability, URL-only remote setup, field validation, key
  preservation/replacement/removal, save errors and unsaved-change dismissal.
  Hidden unfinished remote edits do not block saving a local selection.
- TypeScript, 525 frontend tests and desktop/shared-chat production builds pass.
  Native Rust suites pass on macOS (812 tests, 35 intentionally ignored) and Linux
  (787 tests, 34 intentionally ignored). Linux runs in an isolated source/target
  directory using existing native runtime resources; no installed app, service
  registration, personal settings or active model was stopped or replaced.

The unload/reload tests use deterministic services and native process fixtures;
this validation does not claim a new benchmark of physical GPU generation on the
Qwen Image model on Linux. The image engine and its
hardware placement are reused rather than changed by this feature.

## Long chats, edited and regenerated turns — 2026-12-24

Measured on one Windows 11 PC, in headless Chrome, before and after the change:

| Case | Before | After |
| --- | --- | --- |
| Refresh of a streamed 32 KB mixed answer, mean | 50.2 ms | 6.8 ms |
| The same refresh at 32 KB | 80.3 ms | 4.9 ms |
| Refresh of one streamed 16 KB code block, mean | 38.2 ms | 26.5 ms |
| Refresh of an answer after 20 turns, mean | 27.5 ms | 8.7 ms |
| Render a chat with 20 answers, median | 184.9 ms | 101.3 ms |
| Read the headers of 8 local GGUF models again | 133 ms | 0.6 ms |

The shared chat, served by the native backend, streamed one 32 KB answer from a
scripted engine twice per version. Main-thread tasks over 50 ms fell from 102
and 64 to 7 and 8, and their total from 7.7 and 4.7 s to 0.5 and 0.6 s.

- The same browser setup covered editing, stopping an edit, regenerating, an
  unreachable model, refused requests, kept drafts and files, and a phone layout.
  The composer's drafts were checked only there: unit tests here have no DOM.
- Twelve unit tests cover replacing a turn. Each one fails when the code it
  checks is broken on purpose.
- Native Windows tests pass (736, 33 ignored). 552 of 564 frontend tests pass;
  the other 12 expect English number formats and also fail without this change
  on an Italian system. The same five script tests fail with and without it.
- TypeScript and both production builds pass. Clippy reports no warning on a
  changed line.

Inference speed itself is unchanged. No real model generated these answers, and
the desktop window, macOS and Linux were not exercised.
