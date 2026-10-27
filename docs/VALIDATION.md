# Validation

## Optional startup service, 27 October 2026

The desktop now runs inference as the current user without installing a system
service. Only explicitly enabling **Runner before login** installs the native
service. Disabling it removes the integration and restores the previous desktop
startup preferences. Ordinary Stop preserves the installed integration.

Validation of this iteration includes:

- 52 frontend tests, TypeScript checks and a production frontend build.
- 72 macOS Rust tests (four opt-in tests skipped) and Clippy with warnings denied.
- 67 Linux Rust tests (five opt-in tests skipped) and Clippy with warnings denied
  in an isolated staging tree on Linux.
- 130 sandboxed Linux helper scenarios and five macOS helper cleanup scenarios.
- Browser fixtures exercise normal Start/Stop without installation, boot switch
  locking during activity, service error isolation, the combined header controls
  and LAN endpoint spacing.
- Filesystem fixtures verify cleanup of known IPC and installer artifacts while
  retaining model sentinels, unknown files and symlinks. Mode changes are blocked
  in the backend while inference is active, as well as in the interface.

Native Windows validation is tracked in the branch CI. It exercises actual SCM
Start/Stop and virtual-account file access, exact ACL rollback, historical model
paths, ownership restoration, operation serialization and profile cleanup.
Earlier permission-only checks did not detect Windows keeping the profile loaded
after Stop, so they are not evidence of complete profile removal. A real started
SCM fixture confirms `DeleteProfileW` can return `ERROR_SHARING_VIOLATION` (32)
after service deletion, no live service-account process and ACL rollback. The
app treats that as committed service removal with explicit pending cleanup,
retaining a retryable journal and returning to desktop mode. It does not force
registry unload or claim that locked profile files have disappeared. Final
native results are recorded below when verified; a physical reboot and the
interactive UAC dialog remain manual validation boundaries.

## Native-service architecture before the optional-service redesign

The following section records validation of the preceding architecture; its
mandatory installation model has been superseded by the optional mode above.

That runner lifecycle used an installed native service on Linux, macOS and
Windows without a desktop inference fallback. Shared framed commands,
inference supervision and shutdown are exercised by the existing control tests;
native modules own OS registration and peer authentication.

Linux readiness was tested with an installed PolicyKit integration. The previous unprivileged `pkcheck --detail` probe was rejected by
PolicyKit itself, even though permissions worked. The new read-only registration
check reports installed/controllable correctly. Real noninteractive systemctl
Start and Stop and the fixed boot-disable helper succeeded. The final source
also passed
61 Linux Rust tests, with five opt-in cases skipped; the installed-service status
test was run explicitly and passed. Source validation used an isolated staging
tree, retaining the normal source checkout.

Local macOS validation passed 64 Rust tests, 46 frontend tests, the production
frontend build and Clippy with warnings denied. A real temporary per-user launchd
job exercised boot disabled, explicit activation, duplicate activation draining,
Stop, restart and the enabled boot check. Runtime staging tests cover verified
manifest files, source preservation, failed-copy rollback, missing-file repair
and bounded generations. No administrator LaunchDaemon was installed during
these tests. The system installer transaction has syntax and source checks;
its OS authorization dialog, cold boot and FileVault behavior remain manual
validation boundaries.

The native Windows lifecycle test passed in CI
with actual SCM installation, restricted virtual account, scoped service
DACL, authenticated named-pipe reply matching the SCM PID, complete IPC Stop,
SCM Start/Stop, automatic/manual startup configuration and service removal while
retaining source/model sentinels. That Windows job also passed Rust tests, a full
desktop build and CPU inference with the bundled engine. Its account was already
elevated, so this does not test the interactive UAC dialog or a physical GPU.
The macOS job passed its full build, CPU inference and launchd smoke test too.
Later source fixes for macOS runtime repair and Windows first-run configuration
have local unit/type-check coverage; inspect the latest main-branch workflow for
its final native results.

## Current source iteration

Locally verified on macOS arm64, using isolated test settings and the bundled
pinned engine:

- TypeScript check, 31 frontend unit tests and production Vite build.
- Rust unit tests for legacy profile migration, alias uniqueness, INI validation,
  unavailable-folder preservation, concurrent settings saves, download safety,
  pagination cursor validation and process ownership.
- Source-mode settings saves preserve an existing stable login entry; development
  builds reject changes that would register a Vite-dependent debug executable.
- A deliberately slow five-second runner shutdown while snapshots and settings
  remain responsive; process transitions do not hold the UI's state locks.
- Real HTTPS connections: private CA trust required, missing/invalid key returns
  401, administrative routes return 404, multiple model aliases pass through,
  streaming delivers its first chunk before upstream completes, and key rotation
  invalidates the old credential. Status contains no key and reports the identity
  actually served even when a custom PEM file changes on disk.
- Stable local CA across hostname changes and Unix private-file permissions.
- Private Unix control socket permissions, peer identity, single ownership,
  message bounds, allowed command dispatch and headless argument validation.
- Actual native headless executable with DISPLAY/WAYLAND unset: two API aliases
  initially unloaded, real requests load and swap profiles, a 4,096-token profile
  override is observed, same-process settings/scan/snapshot control works,
  explicit Stop terminates the headless process and releases the API port and
  private socket, and repeated Start/Stop uses the same configured runner.
- Real CPU inference through CoreState, context allocation, token usage, metrics,
  origin restriction and owned-process cleanup.
- Live Hugging Face pagination returns 48 repositories on two pages. The pinned
  downloader's existing network test covers resume, SHA and refusal to overwrite.
- Browser visual/interaction QA: locked sections are blurred and inert, navigation
  works during a pending stop, exports include all profiles, context/draft/flash
  settings save, live search rejects stale results, load-more appends results,
  auxiliary downloads remain usable, and compact views have no horizontal overflow
  or JavaScript errors. These are explicit test fixtures, not production fake data.
- Thirty-five sandboxed installer scenarios verify rollback after partial failures,
  previous active/enabled state restoration, foreign-unit rejection and incomplete
  rollback reporting. The harness refuses root and never changes OS services.
- Portalled tooltips remain visible beyond card clipping and flip/shift at window
  edges. Themed selectors pass keyboard, outside-click and modal Escape checks;
  numeric fields preserve decimal input and keyboard stepping.
- Rust formatting and `cargo clippy --all-targets -- -D warnings`.

`npm run test:runtime` runs all three opt-in native inference tests after fetching the
pinned 105 MB smoke model. Reports/screenshots are in ignored `artifacts/`, never
committed or shipped. Tests do not require or modify the existing Linux service.

## LAN, settings and profile iteration — 27 October 2026

Validated using isolated fixtures and local native runtime tests; this iteration
does not change a user's Linux settings, OpenCode configuration, tunnel or trust
store as a side effect of testing.

- Real owned CPU engine with separate LAN HTTP and HTTPS listeners: authenticated
  completion, missing/invalid Bearer rejection, admin-route denial, browser-origin
  denial, key rotation, no key in health/status/snapshot, and shutdown cleanup.
- Local self-check verifies TLS chain and the actual advertised certificate name,
  authentication and upstream catalog/health. Its external reachability field is
  explicitly not tested; router/public access is a separate client-side check.
- GGUF fixtures cover actual sampling defaults and template capability hints;
  missing values remain unknown. Startup policy tests separate app login from
  start-with-app and preserve source-mode native startup registration.
- Actual Unix IPC regressions reject settings writes between incompatible old
  and new builds in both directions, preserve enabled LAN settings on disk and
  in memory, and still accept a complete current-build settings save.
- Bounded header inspection: three local HTTP Range cases, rejection of full
  HTTP200 before reading its body, and a separate real pinned Hugging Face file.
- Memory tests include architecture-dependent f16 KV arithmetic, context scaling,
  missing metadata, Qwen hybrid layer masks and MTP exclusion, f32 recurrent state, unified memory, placement and current headroom. Template tests reject unsupported evidence sources and cover explicit effort domains/defaults and tool hints; generated configurations preserve per-profile overrides and Pi level nulls. A separate opt-in check reads an actual bounded Qwen3.8 GGUF prefix.
- Browser fixtures verify sticky save; Save/Discard/X navigation and failure
  handling; late-edit preservation; immediate draft-dependent locks; health
  checks and stale-result suppression; profile creation from either table;
  guided context/sampling and the single read-only Model default mode;
  exact field/ID clipboard contents in client setup;
  desktop and 500px layouts without overflow or JavaScript errors.
- Startup fixtures verify immediate boot configuration without implicit Start/Stop,
  all four dependent options on and locked while boot startup is enabled, preserved
  unrelated drafts, service-authorization failure recovery, and usable Start/Stop
  controls after a stopped daemon leaves stale diagnostic service mode.

Source builds, public certificate copies, diagnostic notes and screenshots remain ignored under `artifacts/`.

## Unified runner lifecycle — 27 October 2026

- The real headless executable replies to Stop, terminates successfully, and
  releases its engine, API port, control socket and ownership lock. A new process
  starts and infers with the unchanged saved settings. Repeated Start is idempotent.
- Start/Stop and boot enable/disable are independent operations. The sandboxed
  installer matrix covers active/inactive and enabled/disabled states, fixed-unit
  ownership, bounded systemd failures and complete/incomplete rollback.
- Boot startup defaults off. Enabling it persists all four dependent startup
  values; disabling it permits normal editing without starting inference.
- Desktop-owned download jobs and file state survive inference Stop and remain
  visible alongside service-owned runner telemetry.
- Browser fixtures cover immediate boot changes with dirty drafts, forced/locked
  startup switches, startup-registration guards, partial failure reconciliation,
  stopped-service restart and compact layouts. No real user's OS startup or
  service configuration was modified for these tests.
- Tray unit tests verify transition labels/disabled actions, active-error Stop
  availability, badge colors and preservation/restoration of the original icon.
  The real headless test verifies its lightweight ready/active status. Native tray
  rendering/menu behavior still needs desktop-environment testing on each OS.

## Platform and deployment limits

The service-removal and persistent-download extension passes 43 frontend tests,
55 Rust tests on macOS and 59 on Linux (four opt-in tests skipped on each).
Clippy with warnings denied passes on both native platforms. Installer removal
checks include 128 sandbox scenarios plus nine focused checks of the minimal
remove command; no administrator access or real service changes were used.
Removal tests cover active/runtime-enabled rollback, absent old runtime paths,
fixed-user scope and postcommit settings preservation. Browser checks cover the
red Danger zone, confirmation/cancellation/error/retry, postcommit warnings, and
the floating settings bar with unchanged layout/anchor while scrolling and Cancel.

Queue tests cover stable IDs, real partial-byte recovery, interrupted states,
unchanged and replaced completed files, final-promotion crash recovery via local
SHA verification, corrupt/oversized/symlink/FIFO journals, pending hydration and
acknowledged pause/close admission. The pinned 1.2 MB Hugging Face test actually
pauses, reloads the journal, resumes the same ID, verifies SHA, refuses duplicates
and downloads again after deletion. Browser checks retain the same DOM card
through three pause/resume cycles and a simulated reopen; hydration/error states
block only download actions. Desktop-native quit confirmation and real OS
install/uninstall approval remain manual desktop checks.

The preceding service-setup changes passed the full
CI run on Linux x64, Windows x64 and macOS arm64. That run predates the removal and
download extension above; it is not evidence of a completed CI run for that extension.

The explicit service-setup iteration was checked with 43 frontend tests, 46 Rust
tests on macOS and 50 Rust tests on Linux (four opt-in tests skipped on each),
plus 77 sandboxed installer/helper scenario executions. The sandbox executes the
generated PolicyKit rule against owner/foreign-user, other-unit and unsupported
verb/action cases; verifies default denial, repeated setup, migration, partial
failure rollback, boot toggles preserving runtime/file state, and recreation of
the private lock directory after a simulated reboot. Command tests verify that
runtime controls cannot prompt or invoke an installer and that permission probes
include the same scoped details as the installed rules.

Browser fixtures verify the actual app's setup/checking/error screens, cancelled
and retried installation, pending-state locks, integrated-platform bypass, no
implicit Start or boot enablement, and narrow layouts. Linux Rust checks use a
separate staging tree; no service was installed or OS startup changed during this
iteration. Live PolicyKit approval and a complete install/reboot cycle still need
testing through the app on a real desktop.

The systemd installer has shell syntax checks and is compiled only on Linux;
macOS headless tests do not establish that Linux installation, polkit prompts,
boot ordering or router forwarding work. The CI matrix compiles and
tests source on Linux x64, Windows x64 and macOS arm64. A configured workflow is
not evidence that a particular run passed; inspect the run for its actual result.

Public reachability must be tested from outside the LAN after router/firewall
configuration. No such result is implied by the local TLS test. GPU profile
performance on Linux also requires testing on the target hardware.

No new release is created for this source iteration. The historical native CI
run predates these changes. Earlier 0.1.2 macOS packaging/signature and
bundled-resource checks do not validate a new source checkout's packaged release.

Signed/notarized distribution and a completely offline source rebuild remain
unverified; see [offline operation](OFFLINE.md).

Model deletion regressions cover stale fingerprints, rollback on settings-save failure, complete split-shard removal, primary/draft profile cleanup and unknown IDs. Catalog tests distinguish receipt matches, imported name/size matches, destination conflicts and files removed after scanning. The opt-in pinned download test now exercises a real verified download, duplicate refusal, deletion and successful re-download while retaining the old scan data. Browser fixtures cover confirmation/cancel, pending-operation controls, row tags, blocked download buttons and availability after deletion.
