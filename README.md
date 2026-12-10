# FluxWB

A desktop mod manager and updater for Minecraft on Windows and Linux. It works with instances from any launcher (Modrinth App, Prism/MultiMC, CurseForge, vanilla and others), pulls mods from Modrinth, CurseForge and GitHub, and can sync mods and settings between instances.

![Library](docs/screenshots/library.png)

## Features

- **Instances from any launcher.** Scan for Modrinth App, Prism/MultiMC, CurseForge, ATLauncher, GDLauncher and vanilla instances, or add any folder.
- **Library.** Every mod, resource pack and shader, identified by file hash on Modrinth, then CurseForge, then any GitHub repo you linked. Enable/disable (`.disabled`, like the Modrinth App and Prism), bulk actions, move to trash, and a banner for problems: duplicates, wrong loader or Minecraft version, incompatibilities and missing dependencies. It refreshes by itself when files change outside FluxWB, and you can drop jars or zips onto the window.
- **Updates.** Check one instance or all of them, on launch or on a schedule, with optional notifications. Release, beta and alpha channels globally or per mod; pin mods; preview a move to another Minecraft version. Every update is snapshotted, so you can roll back a batch or a single file from History.
- **Browse.** Search Modrinth and CurseForge together (duplicates merged), with version, loader, category and a one-click **client-side only** filter. Suggestions for the instance (missing dependencies, common pairings, popular with your mods), project pages, and installs that pull in required dependencies.
- **GitHub releases.** Paste a repo link, pick the right `.jar` (picked automatically by loader and version, or by your own pattern), and keep getting its new releases as updates.
- **Sync.** Copy, mirror or smart-sync mods, configs, packs, options and more between instances, with a full diff preview, conflict policy, glob filters and saved profiles. Smart sync downloads the right mod versions for a target on another Minecraft version.
- **Export and import.** `.mrpack` (Modrinth modpack), JSON, text or CSV. Import a `.mrpack` into an instance or a new folder.
- **Presets.** Save a set of mods ("performance pack") and install it into any instance with the right versions.
- **Safe by default.** Nothing is deleted outright: replaced files go into snapshots, removed ones to the trash. Downloads are verified by hash, paths can't leave the instance folder, and API keys live only in your system keychain.

| Browse                                 | Updates                                  | Sync                               |
| -------------------------------------- | ---------------------------------------- | ---------------------------------- |
| ![Browse](docs/screenshots/browse.png) | ![Updates](docs/screenshots/updates.png) | ![Sync](docs/screenshots/sync.png) |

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

For Microsoft sign-in (needed to launch the game), see [docs/AUTH_SETUP.md](docs/AUTH_SETUP.md).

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
pnpm dev      # run the desktop app with hot reload
pnpm build    # build installers into target/release/bundle
```

Checks:

```sh
pnpm lint && pnpm typecheck && pnpm test
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
```

If something goes wrong, **Logs → Copy debug info** copies the app version, platform, settings (never your keys) and recent activity for a bug report.

## Repository layout

- `apps/desktop`: the Tauri app (React frontend in `src`, Rust backend in `src-tauri`)
- The website and cloud API (WebBeck sign-in, sessions, `/config`) live in the separate [FluxWB-Website](../FluxWB-Website) project, served at `fluxwb.webbeck.org`.

## Releases

Pushing a tag like `v0.1.0` runs `.github/workflows/release.yml`. It builds the Windows and Linux installers and attaches them to a draft GitHub release.
