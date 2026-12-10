# Progress

The spec is in [insturctions.md](insturctions.md). The project was renamed from ModSync to FluxWB.

## Done

### Milestone 1: scaffold and app shell

- Tauri 2, React 19, TypeScript (strict), Vite, Tailwind 4, TanStack Query, Zustand
- App shell: instance sidebar (search, empty state), top-bar section tabs, content area with placeholder screens
- Dark and light themes (original amber-on-slate design, own logo in `branding/logo.svg`)
- SQLite database with numbered migrations (`src-tauri/src/db.rs`)
- Settings screen and storage: theme, allowed release channels, auto-check on launch, check schedule, parallel downloads
- API keys (CurseForge, GitHub) stored only in the OS keychain; the UI can set or clear them but never reads them back
- Movable data folder: Settings → Storage. Copies the database to the new folder (an existing database there is backed up, never overwritten), saves the choice in a pointer file in the default folder, and restarts. If the chosen folder goes missing, FluxWB falls back to the default and says so.
- Windows installer lets users pick per-user or all-users install and the install folder (NSIS `installMode: both`)
- UI strings go through `t()` with `src/locales/en.json`, ready for more languages
- ESLint, Prettier, clippy and rustfmt are all clean; 7 Rust unit tests
- GitHub Actions release workflow: Windows (NSIS, MSI) and Linux (AppImage, deb) on `v*` tags

## Next

### Milestone 2: instance management

Manual add (instance root or `mods` folder), auto-detect for each launcher including Flatpak Prism, reading launcher metadata, and the instance list in the sidebar. The cancellable job runner with progress events arrives here, along with its first user (the scan).

## Known issues and notes

- The Linux build has only been set up for CI, not tested on a Linux machine yet.
- The Modrinth User-Agent needs a public GitHub repo URL. It's undecided until the repo has a remote.
- When rollback snapshots arrive (milestone 4), moving the data folder must copy the snapshots folder too, not just the database.
- `insturctions.md` is excluded from Prettier so the spec is left as written.
