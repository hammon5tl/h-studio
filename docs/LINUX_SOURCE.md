# Run the source on Ubuntu 24.04

The following builds and runs the native app without publishing or installing a
new release. Run it as your normal desktop user, not with `sudo`.

## One-time prerequisites

Install native development dependencies with OS administrator authentication:

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libssl-dev \
  libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev \
  librsvg2-dev patchelf cmake ninja-build libvulkan-dev glslc spirv-headers \
  curl git ca-certificates
```

Install Node.js 22.15+ from [Node.js](https://nodejs.org/en/download) and Rust 1.90+
through [rustup](https://rustup.rs/), then reopen the terminal. The distro's older
Node/Rust packages may not meet these minimum versions. Check `node --version`
and `rustc --version` before compiling.

## Update and launch

Before updating or rebuilding the native core, click **Stop runner** in the app.
This ends the complete runner process, including its control socket and network
listeners. Close the old desktop app, then use the source checkout:

```sh
cd /path/to/llama-deck
git pull --ff-only
npm ci
npm run runtime:prepare
npm run tauri -- dev
```

The first runtime build compiles the pinned Vulkan/CPU engine. Subsequent runs
reuse its cache. The native app owns the engine; no external llama.cpp installation
is used. Keep this terminal open during development. Editing the frontend updates
the interface; Rust changes rebuild the core.

Desktop login startup is disabled in `tauri dev`: its interface depends on the
Vite development server. Unrelated settings changes preserve any existing login
entry. The headless Linux boot service remains available in development.

For a stable executable built locally, without creating an installer/release:

```sh
npm run tauri -- build --no-bundle
```

Do not start this alongside another Llama Deck instance on the same API port.
The default port differs from the older `llama-local` service's port, but both
runners still compete for the same GPU memory.

## Profiles and existing model files

Add each existing model directory in Settings. A folder is scanned without moving
or duplicating weights. Enable API profiles for complete main GGUF models; select
a helper in the profile's draft field. The helper need not share a folder with its
main model. It must remain readable at its configured path.

An ordinary Qwen profile and a DFlash profile can refer to the same Qwen GGUF with
different API aliases and context/draft settings. The external harness selects the
alias. Only one main profile is resident at a time; switching aliases can unload
and reload weights.

## Runner lifecycle and startup before graphical login

The app opens directly without installing a service or requesting administrator
approval. **Start runner**, the tray and **Start runner with app** launch the
bundled engine as your user. Stop and Quit terminate that managed process.
Closing into the tray keeps it running.

**Runner before login** is the first Desktop startup option and is off by default.
Stop the runner before changing it. Enabling it explicitly installs/enables the
systemd service and scoped controls through the OS approval dialog, leaving the
runner stopped. Start and Stop then control that service without further
approval. Other startup switches are on and locked while boot mode is enabled.

Turning the option off removes the unit, PolicyKit integration, fixed helper and
managed locks/caches. It restores your desktop startup choices and returns all
ordinary controls to the desktop runner. Models, downloads, credentials, settings
and source remain available. Existing legacy manual services can also be removed
from the Settings **Danger zone**. Cancelling approval preserves the previous
mode; unrelated unsaved settings stay available separately.

Only optional boot startup requires systemd, PolicyKit and persistent binary,
runtime and data paths. Use the native package or a stable source build for that
feature; temporary AppImage mounts cannot host it. Ordinary inference works
without this integration. A LUKS disk must still be unlocked before boot services
can read it; the runner cannot bypass encryption.

Stop the runner before rebuilding source, reopen the rebuilt app and press Start.
The app handles the selected owner; no terminal service command is required.
Desktop login startup requires a stable native build because a development UI
depends on its Vite server. See [service management](SERVICES.md) for all OSes.

Unsaved settings use a floating bottom action bar, outside the page layout.
**Cancel** discards the draft; **Save changes** applies it. Both remain reachable
while scrolling. Immediate startup changes already applied by their own switches
are saved separately and are not undone by cancelling an unrelated draft.

## Existing inference software

Before testing Llama Deck, stop any other inference runner that competes for its
API ports or GPU memory. Keep existing weights and configuration until the new
setup has been validated; model folders can be scanned in place.
