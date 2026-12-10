# FluxWB

A desktop mod manager and updater for Minecraft on Windows and Linux. It works with instances from any launcher (Modrinth App, Prism/MultiMC, CurseForge, vanilla and others), pulls mods from Modrinth, CurseForge and GitHub, and can sync mods and settings between instances.

> Early development. See [PROGRESS.md](PROGRESS.md) for what works today.

## Features (planned)

- Find instances automatically or add any folder by hand
- Identify installed mods, resource packs and shaders by file hash
- Check for and install updates, with snapshots so any update can be rolled back
- Search Modrinth and CurseForge together, including a client-side-only filter
- Copy or sync mods, configs and packs between instances

## Install

Download the latest installer from the Releases page:

- **Windows:** the `.exe` installer lets you choose to install for just yourself or for all users, and pick the install folder (for example `C:\Program Files\FluxWB`). An `.msi` is also provided.
- **Linux:** `.AppImage` (any distro) or `.deb` (Debian/Ubuntu).

### Where FluxWB keeps its data

By default the database, cache and rollback snapshots live in your user data folder (`%APPDATA%\dev.fluxwb.app` on Windows, `~/.local/share/dev.fluxwb.app` on Linux). To move them, go to **Settings → Storage → Change…**. FluxWB copies its data to the new folder and restarts. The old copy is left in place, so you can delete it once you're happy.

## CurseForge API key

CurseForge features need your own free API key:

1. Sign in at [console.curseforge.com](https://console.curseforge.com/).
2. Open **API keys** and copy your key.
3. In FluxWB, paste it into **Settings → API keys → CurseForge API key** and click **Save**.

The key is stored in your system keychain (Windows Credential Manager, or Secret Service on Linux) and never written to a file. A GitHub token is optional and raises GitHub's limit of 60 requests per hour.

## Building from source

Prerequisites:

- [Node.js](https://nodejs.org/) 20+ and [pnpm](https://pnpm.io/) 9
- [Rust](https://rustup.rs/) stable
- **Windows:** Visual Studio C++ Build Tools and WebView2 (preinstalled on Windows 10/11)
- **Linux (Debian/Ubuntu):**
  ```sh
  sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf build-essential
  ```

```sh
pnpm install
pnpm tauri dev      # run the app with hot reload
pnpm tauri build    # build installers into src-tauri/target/release/bundle
```

Checks:

```sh
pnpm lint && pnpm typecheck
cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings
```

## Releases

Pushing a tag like `v0.1.0` runs `.github/workflows/release.yml`. It builds the Windows and Linux installers and attaches them to a draft GitHub release.
