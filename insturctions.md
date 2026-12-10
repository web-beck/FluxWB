# Project: FluxWB — a cross-platform Minecraft mod manager & updater

You are building **FluxWB**, a desktop app for Windows and Linux that manages and updates Minecraft mods (and resource packs / shaders) across multiple game instances from any launcher. Think "the content tab of the Modrinth App, but launcher-agnostic, multi-source, and with instance syncing." Take inspiration from Modrinth's clean dark UI, but use an original design and branding (no Modrinth logos, colors-as-brand, or names in the UI chrome).

Start in plan mode: read this whole spec, propose an architecture and milestone plan, ask me any blocking questions, then build milestone by milestone. Commit after each milestone. Keep a `PROGRESS.md` updated with what's done, what's next, and known issues.

---

## 1. Tech stack (use unless you have a strong reason not to — tell me if so)

- **Tauri 2** (Rust backend) + **React + TypeScript + Vite** frontend + **Tailwind CSS**
- State/data fetching: TanStack Query on the frontend; Zustand for UI state
- Rust crates (suggestions): `reqwest` (rustls), `tokio`, `serde`, `zip`, `sha1`, `sha2`, `murmur2` (or own impl), `notify` (file watching), `keyring` (OS secret storage), `rusqlite` (local cache DB), `directories`, `thiserror`, `tracing`
- Targets: Windows (MSI/NSIS), Linux (AppImage + .deb; make sure it works from Flatpak-installed launcher paths too)
- GitHub Actions workflow that builds both platforms on tag push

All network and filesystem work happens in Rust; the frontend calls Tauri commands and listens to events for progress.

---

## 2. Core concepts

**Instance** = a folder containing `mods/` (and optionally `config/`, `resourcepacks/`, `shaderpacks/`, `options.txt`). Each instance has: display name, path, Minecraft version, mod loader (Fabric / Quilt / Forge / NeoForge / vanilla), loader version, icon, source launcher.

**Installed content** = a file in an instance, identified by hash and linked (if possible) to a project on Modrinth, CurseForge, or GitHub.

### 2a. Instance discovery

- **Manual add:** the user pastes or browses to a path (either an instance root or a `mods` folder directly). Validate it, then save it to a persistent list.
- **Auto-detect** (opt-in "Scan for instances" button), known default locations on both OSes:
  - Modrinth App profiles (Windows `%APPDATA%\ModrinthApp\profiles`, Linux `~/.local/share/ModrinthApp/profiles`)
  - Prism Launcher / MultiMC (`instances/`, including the Flatpak path `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/instances`). Read `mmc-pack.json` for version and loader.
  - CurseForge app (`~/curseforge/minecraft/Instances`). Read `minecraftinstance.json`.
  - Vanilla `.minecraft` (`%APPDATA%\.minecraft`, `~/.minecraft`)
  - ATLauncher, GDLauncher if feasible
- If MC version or loader can't be read from launcher metadata, infer it from the mods' metadata, and always let the user override it manually.
- **Instance picker:** a sidebar list of saved instances (icon, name, version, loader badge), like the Modrinth App's left rail. Searchable. Remove, rename, and re-scan actions.

### 2b. Reading installed mods

For each `.jar` (and `.jar.disabled`) in `mods/`:

- Parse metadata: `fabric.mod.json`, `quilt.mod.json`, `META-INF/mods.toml` (Forge), `META-INF/neoforge.mods.toml`, legacy `mcmod.info`. Extract id, name, version, authors, description, icon (from inside the jar), declared dependencies, and environment (client/server/both) where available.
- Compute hashes: SHA-1 and SHA-512 (Modrinth) and the CurseForge fingerprint (MurmurHash2, seed 1, with whitespace bytes 9/10/13/32 stripped).
- Identify the source, in this order:
  1. Modrinth bulk lookup by hash (`POST /v2/version_files`)
  2. CurseForge fingerprint match (`POST /v1/fingerprints/432`)
  3. A GitHub link stored by the user
  4. Otherwise mark it "Unknown / local", and let the user manually link it to a project.
- Cache results in SQLite keyed by hash so rescans are instant.
- Also list resource packs and shader packs (zip files). Identify them by hash the same way.

---

## 3. Content sources

### Modrinth (API v2, `https://api.modrinth.com/v2`)

- **Must** send a descriptive `User-Agent` (e.g. `FluxWB/<version> (github.com/<me>/FluxWB)`) and respect the rate-limit headers.
- Search with facets: project type, MC version, loader, categories, **client-side / server-side support**, and sort (relevance, downloads, follows, newest, updated). Use infinite scroll or pagination.
- Bulk update check: `POST /v2/version_files/update` with hashes, loaders, and game_versions.
- Project pages: gallery, description (render markdown safely), versions list, changelogs, dependencies.

### CurseForge (API v1, `https://api.curseforge.com/v1`)

- Requires an API key. The user enters their own key in Settings (from console.curseforge.com). Store it in the OS keychain via `keyring`, never in plaintext config, and **never hardcode or commit a key**. If no key is set, CurseForge features show a friendly "Add your API key" state instead of breaking.
- Search (gameId 432, classId 6 for mods, plus resource packs and shaders), with version, loader, and sort filters.
- Fingerprint matching, file lists, changelogs.
- Respect `allowModDistribution`: if a file has no `downloadUrl` (the author blocked third-party downloads), show an "Open on CurseForge" button that opens the browser instead of downloading.

### GitHub

- The user pastes a repo URL (`github.com/owner/repo`) or a release URL.
- Fetch releases via the REST API. Show the asset list and auto-pick the right `.jar` with heuristics: the filename contains the loader and MC version, ignore `-sources` / `-dev` / `-javadoc` jars. Let the user override the choice and optionally save a per-mod regex for asset matching.
- Track the mod: store repo plus the chosen asset pattern, and check for newer releases (with an optional "include pre-releases" toggle).
- Optional GitHub token in Settings (keychain) to raise the 60 requests/hour unauthenticated limit.
- Verify the asset digest when GitHub provides one.

### Unified search & recommendations ("Browse" tab)

- One search bar with source tabs (All / Modrinth / CurseForge). In "All", merge and de-duplicate results that are the same project on both platforms (match by slug/name and author; prefer Modrinth when duplicated, configurable).
- Filters are pre-filled from the selected instance's MC version and loader.
- **"Client-side only" quick filter** (a main use case for me).
- Recommendations on the Browse landing page:
  - Popular and trending for this version/loader
  - "Popular with mods you have": category overlap with installed mods
  - Missing common pairings, e.g. has Sodium but no Iris, has EMF but no ETF, library mods required by installed mods
  - Recently updated
- One-click install into the current instance, with **automatic dependency resolution** (required deps installed, optional deps offered, incompatible ones warned about).

---

## 4. Updating (the core feature)

- A **"Check for updates" button** per instance, plus "Check all instances". Optional auto-check on launch and on a schedule.
- The update list shows: mod name, current → new version, source, release channel (release/beta/alpha), and an expandable changelog.
- **Update all**, **update selected**, or update a single mod.
- Per-mod options: **pin/hold** (never update), and a release channel preference (stable only vs. allow beta).
- Global setting: allowed release channels (default: release only).
- **Before any update batch, take a snapshot** (a zip or copy of the replaced jars plus a manifest) so the user can **roll back** the whole batch or a single mod from a "History" view.
- Downloads: parallel with a configurable concurrency limit, a progress UI, verification of hashes after download, writes to a temp file followed by an atomic rename, and the old jar removed only after the new one is verified.
- **Detect if Minecraft is running** for that instance (locked files or a java process using that path). Warn and block writes until it closes.
- Handle MC version upgrades: an "Upgrade instance to version X" dry run that shows which mods have compatible versions and which would be left behind.

---

## 5. Instance sync / copy

A "Sync" screen to copy or sync folders and files between instances:

- Pick a **source** and one or more **targets**.
- Choose what to sync with checkboxes: `mods`, `config`, `resourcepacks`, `shaderpacks`, `options.txt`, `servers.dat`, `saves` (off by default, with a warning), plus custom paths and glob include/exclude patterns.
- Modes:
  - **Copy / merge:** add missing items and leave extra items in the target alone
  - **Mirror:** make the target match the source, **including deletions** (requires a confirmation dialog listing what will be deleted)
  - **Smart mod sync:** sync by _project identity_, not by file. If the target has a different MC version or loader, fetch the compatible version of each mod from its source instead of copying the jar. Report mods with no compatible version.
- **Always show a diff preview first:** added, updated, deleted, conflicts, unchanged (collapsed). Offer a dry-run toggle.
- Conflict policy: newer wins / source wins / skip / ask per file.
- Snapshot the target before syncing (reuse the rollback system).
- Save sync setups as named **"Sync profiles"** that can be re-run in one click.

---

## 6. Extra features (build after the core works)

- **Enable/disable mods** with a toggle (rename to `.jar.disabled`, compatible with Modrinth App and Prism), plus bulk enable/disable.
- **Duplicate and conflict detection:** two versions of the same mod, missing required dependencies, mods for the wrong loader or MC version, declared incompatibilities.
- **Export/import:** export an instance's mod list as a `.mrpack` (Modrinth modpack format), as a shareable JSON/text list, or as a CSV. Import a `.mrpack` into an existing or new folder.
- **Presets:** save a set of mods (e.g. "my performance pack: Sodium, Lithium, …") and apply it to any instance, resolving correct versions.
- **Drag and drop** jars onto the window to add them to the current instance.
- **File watcher:** auto-refresh the list when the mods folder changes externally.
- **Notifications** (system tray, optional): "5 updates available in Fabric 26.4."
- **Content table** like the Modrinth App: icon, name, author, version, filename, enable toggle, update button, delete (move to OS trash, not hard delete), and a "…" menu (open on website, show in folder, view changelog, pin, link to project). Sort, filter by type (Mods / Resource Packs / Shaders), and multi-select bulk actions.
- **Settings:** theme (dark default, light option), API keys, concurrency, update channels, auto-check schedule, cache clearing, default download behavior, language-ready strings (i18n structure even if English-only for now).
- **Logs view** for app operations, with a "copy debug info" button for bug reports.

---

## 7. Version handling

Minecraft now uses year-based versions (e.g. `26.4`) alongside legacy `1.x.y` versions. Don't assume the `1.` prefix anywhere. Use the version lists from the Modrinth/CurseForge APIs rather than hardcoded lists, and write version comparison that handles both schemes. Mod version strings are messy (e.g. `1.4.1+mc26.4`, `3.3.16-fabric-26.4`), so compare by the API's publish date and version ID, not by parsing mod version strings.

---

## 8. Quality requirements

- Never lose user data: every destructive operation has a preview, a confirmation, and a snapshot or trash fallback.
- All long operations are cancellable and report progress to the UI.
- Graceful offline mode: show installed mods from cache and disable network actions with a clear message.
- Rust unit tests for: metadata parsing (with fixture jars for each loader), hash/fingerprint functions (test against known values), version matching, sync diff logic, and GitHub asset-picking heuristics. Integration tests that mock the HTTP APIs.
- Strict TypeScript, ESLint and Prettier, `cargo clippy` clean.
- Sanitize and sandbox any rendered markdown or HTML from mod descriptions (no script execution, links open in the external browser).
- Validate every path written to and refuse to write outside the selected instance (zip-slip protection on `.mrpack` import).
- README with setup, how to get a CurseForge API key, screenshots, and build instructions for Windows and Linux.

---

## 9. Suggested milestones

1. Scaffold Tauri + React + Tailwind, app shell (sidebar instance rail, top bar, content area), settings storage, CI build.
2. Instance management: manual add, auto-detect, metadata reading.
3. Installed content scanning: jar parsing, hashing, Modrinth hash identification, content table UI, enable/disable, delete to trash.
4. Modrinth update checking and updating, with snapshots and rollback.
5. Modrinth browse/search/install with dependency resolution.
6. CurseForge integration (key handling, fingerprints, search, updates, distribution-blocked handling).
7. GitHub source (link, release tracking, asset heuristics).
8. Unified search, de-duplication, and recommendations.
9. Instance sync (diff preview, modes, smart mod sync, sync profiles).
10. Extras: export/import `.mrpack`, presets, conflict detection, notifications, file watcher, polish.

At each milestone, the app should build and run. Show me what changed and how to test it before moving on.
