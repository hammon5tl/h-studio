# Llama Deck

Llama Deck is a desktop model runner for Linux, Apple Silicon macOS and Windows.
It bundles llama.cpp and serves an OpenAI-compatible API to external coding agents.
It has no embedded chat or coding harness.

Add a model folder or download a GGUF, enable its **API profile**, and start the
runner. Requests select the profile by its API alias. The router loads that model
on demand and replaces the previous resident model when necessary. There is no
manual model-loading action in the interface.

## Features

- A bundled, pinned llama.cpp runtime with native Metal, Vulkan and CPU backends.
- Folder scanning, including LM Studio downloads, without copying model weights.
- Multiple API profiles per model, each with its own alias, context and inference
  options; optional draft-model associations for supported speculative decoding.
- Live Hugging Face search, pagination, quantization selection, and transparent
  memory planning with separate weight, KV-cache and working-buffer estimates.
- Resumable, revision-pinned downloads with size, free-space and SHA-256 checks.
- Runner state, machine telemetry, inference activity, token rates and logs.
- Field-by-field connection steps and multi-profile exports for coding clients.
- Optional authenticated LAN inference and HTTPS with managed or custom certificates.
- Local endpoint health checks for listener, authentication, TLS and upstream readiness.
- Independent desktop login startup and Linux systemd startup before graphical login.

Model weights and compiled application/runtime binaries are **not committed**.
The same Rust core and React interface build natively on the three supported platforms.

## Use

1. Open **Model library** and add a GGUF folder, or use **Discover**.
2. Create an **API profile**, choose its model and alias, and enable the profile.
   Profiles hold context, sampling and optional draft settings. Models themselves
   are files, not harness entries; a draft alone is not a chat model.
3. Start the runner. Starting the router does not load model weights.
4. Open **Connections**, choose local/LAN/SSH/HTTPS, and follow the client’s setup steps.
5. Select a profile in the external harness and send a request.

The private API defaults to `http://127.0.0.1:8082/v1`. Keep it on loopback.
For another computer, enable the LAN listener (default `8083`), use SSH, or
configure HTTPS (default `8443`). See [remote access](docs/REMOTE_ACCESS.md).

Local inference works offline once the app and complete model artifacts are present.
Search and new downloads use Hugging Face. No hosted account, license activation,
analytics service, or automatic model/runtime updater is required.

Installing the app does not take over an existing runner or occupied port. Stop
any competing runner before starting Llama Deck. Configure boot startup in Settings.

## Run from source

Use Node.js 22.15+ and Rust 1.90+. Install the native prerequisites described in
[Tauri's documentation](https://v2.tauri.app/start/prerequisites/), plus CMake.
Linux and Windows Vulkan builds also need Vulkan development tools. The CI
workflow records the native build dependencies.

```sh
npm ci
npm run runtime:prepare
npm run tauri -- dev
```

`tauri dev` starts the native app with the live frontend, not a packaged release.
`runtime:prepare` compiles the engine pinned by `runtime.lock.json`; subsequent
runs reuse its cache. Only opening Vite in a browser does not start the Rust core.

See [Linux source setup](docs/LINUX_SOURCE.md) for a complete Ubuntu setup and
[release builds](docs/RELEASES.md) for other platforms. The supported release
matrix is Linux x64, Windows x64 and macOS arm64; Intel Mac builds are excluded.

```sh
npm run check
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml --check
npm run build
```

Optional actual CPU inference test with the bundled engine and a pinned 105 MB model:

```sh
npm run test:runtime
```

These source changes do not require creating a release or committing build outputs.
See [validation](docs/VALIDATION.md) for what has actually been tested.

## Limits

- Normal inference runs as your user without service installation or administrator
  approval. Optional **Runner before login** installs the native system service;
  turning it off removes that integration and restores normal desktop operation.
  Start/Stop use the selected runner consistently. Stop before changing modes.
  Encrypted disks still need unlocking during boot. See [runner lifecycle](docs/SERVICES.md).
- The public catalog supports public, ungated repositories; no Hugging Face sign-in
  or license-acceptance flow is implemented.
- Individual split GGUF downloads are disabled; import complete shard groups.
- Download destinations must support hard links, such as ext4, APFS or NTFS.
- Memory labels estimate whether weights and working memory fit. They do not
  guarantee speed, compatibility, a specific context size or successful GPU allocation.
- Slots describe inference work, not complete conversations or client workspaces.
- GPU telemetry depends on OS and driver support; unavailable values remain unavailable.

## Documentation

- [Architecture and trust boundaries](docs/ARCHITECTURE.md)
- [Models, profiles and defaults](docs/PROFILES.md)
- [Harness connections](docs/CONNECTIONS.md)
- [HTTPS access and router setup](docs/REMOTE_ACCESS.md)
- [Linux source setup](docs/LINUX_SOURCE.md)
- [Discovery estimates](docs/DISCOVERY.md)
- [Offline use](docs/OFFLINE.md)
- [Release builds](docs/RELEASES.md)
- [Validation](docs/VALIDATION.md)

Application source: MIT. Bundled components retain their own licenses and notices.
Model weights retain their publisher's license and are never included in the repository.
