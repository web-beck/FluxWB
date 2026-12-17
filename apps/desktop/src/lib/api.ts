import { invoke } from "@tauri-apps/api/core";
import type { ColorKey } from "./colors";

// Mirrors the Rust command types in src-tauri/src.
export type Theme = "dark" | "light";
export type Channel = "release" | "beta" | "alpha";

export interface Settings {
  theme: Theme;
  downloadConcurrency: number;
  allowedChannels: Channel[];
  autoCheckOnLaunch: boolean;
  autoCheckHours: number;
  /** Which copy to show when a project is on both Modrinth and CurseForge. */
  preferSource: "modrinth" | "curseforge";
  notifyUpdates: boolean;
  /** Custom colors over the theme, keyed by ColorKey (lib/colors.ts). */
  colors: Partial<Record<ColorKey, string>>;
  /** Launch defaults every instance inherits. */
  launch: LaunchOptions;
  worldBackups: BackupSettings;
}

export type BackupSchedule = "off" | "exit" | "daily";
export interface BackupSettings {
  schedule: BackupSchedule;
  /** Scheduled backups kept per world. */
  keep: number;
}

export interface World {
  folder: string;
  name: string;
  gameMode: "survival" | "creative" | "adventure" | "spectator" | null;
  hardcore: boolean;
  /** Milliseconds since the epoch. */
  lastPlayed: number | null;
  version: string | null;
  seed: string | null;
  size: number;
  icon: string | null;
  backups: number;
}

export interface WorldBackup {
  file: string;
  /** Milliseconds since the epoch. */
  createdAt: number;
  auto: boolean;
  size: number;
}

export interface Datapack {
  file: string;
  enabled: boolean;
  description: string | null;
  icon: string | null;
}

export interface Server {
  name: string;
  address: string;
  icon: string | null;
}

/** A starred server, joined with `instanceId`. */
export interface Favorite {
  instanceId: number;
  name: string;
  address: string;
}

export interface Screenshot {
  instanceId: number;
  fileName: string;
  /** Show with `convertFileSrc`; listing allows exactly these files. */
  path: string;
  /** Milliseconds since the epoch. */
  takenAt: number;
  size: number;
}

/** Java news or patch notes from Mojang's launcher feed. */
export interface NewsItem {
  id: string;
  kind: "news" | "release" | "snapshot";
  title: string;
  /** YYYY-MM-DD */
  date: string;
  text: string;
  image: string | null;
  /** The article on minecraft.net (news only; patch notes open with `patchNotes`). */
  url: string | null;
}

export interface ServerEdit {
  name: string;
  address: string;
  /** The row's place in the list as read; null for a new server. */
  index: number | null;
}

export interface ServerStatus {
  /** A string with § codes or a JSON text component. */
  motd: unknown;
  version: string | null;
  protocol: number | null;
  online: number | null;
  max: number | null;
  sample: string[];
  favicon: string | null;
  latencyMs: number | null;
}

export interface LoaderVersion {
  version: string;
  stable: boolean;
}

export type QuickPlay = { type: "world"; folder: string } | { type: "server"; address: string };

export type OnLaunch = "stay" | "minimize" | "hide";

/** A fix the crash helper can apply in one click. */
export type CrashFix =
  { type: "installMod"; slug: string } | { type: "setMemory"; mb: number } | { type: "autoJava" };
export interface CrashFinding {
  kind: "missing" | "version" | "java" | "memory" | "jvm" | "mixin" | "suspect" | "native";
  title: string;
  detail: string;
  fix: CrashFix | null;
}
export interface Crash {
  summary: string;
  exitCode: number | null;
  /** The crash report (or JVM crash log) written in that session. */
  report: string | null;
  findings: CrashFinding[];
}
/** Unset (null) fields inherit: an instance's from the global defaults, the defaults from FluxWB's own. */
export interface LaunchOptions {
  javaPath: string | null;
  minMemoryMb: number | null;
  maxMemoryMb: number | null;
  jvmArgs: string | null;
  /** An instance's entries go on top of the global ones. */
  env: Record<string, string>;
  width: number | null;
  height: number | null;
  fullscreen: boolean | null;
  preLaunch: string | null;
  postExit: string | null;
  onLaunch: OnLaunch | null;
}

export interface SecretStatus {
  curseforge: boolean;
  github: boolean;
}
export type SecretName = keyof SecretStatus;

export interface DataDir {
  current: string;
  default: string;
  fallback: boolean;
}

export const LOADERS = ["fabric", "quilt", "forge", "neoforge", "vanilla"] as const;
export type Loader = (typeof LOADERS)[number];
export type Launcher =
  "modrinth" | "prism" | "curseforge" | "atlauncher" | "gdlauncher" | "vanilla" | "manual" | "fluxwb";

export interface InstanceMeta {
  name: string;
  launcher: Launcher;
  mcVersion: string | null;
  loader: Loader | null;
  loaderVersion: string | null;
  icon: string | null;
}

export interface Instance extends InstanceMeta {
  id: number;
  /** The game folder, the one that holds `mods/`. */
  path: string;
  /** Version/loader were set by hand; re-detecting resets this. */
  metaLocked: boolean;
  iconUrl: string | null;
  /** The icon is one the user picked in FluxWB. */
  customIcon: boolean;
  /** The folder no longer exists. */
  missing: boolean;
  /** Seconds played in FluxWB. */
  playtime: number;
  /** Unix seconds of the last game start. */
  lastPlayed: number | null;
}

export interface FoundInstance extends InstanceMeta {
  path: string;
  addedId: number | null;
}

export type InstanceEdit = Pick<InstanceMeta, "name" | "mcVersion" | "loader" | "loaderVersion">;

export const CONTENT_KINDS = ["mod", "resourcepack", "shader"] as const;
export type ContentKind = (typeof CONTENT_KINDS)[number];
export const CONTENT_DIRS: Record<ContentKind, string> = {
  mod: "mods",
  resourcepack: "resourcepacks",
  shader: "shaderpacks",
};
export type Side = "client" | "server" | "both";
export type SourceKind = "modrinth" | "curseforge" | "github";

export interface JarMeta {
  loaders: Loader[];
  id: string | null;
  name: string | null;
  version: string | null;
  authors: string[];
  description: string | null;
  icon: string | null;
  side: Side | null;
  dependencies: { id: string; kind: "required" | "optional" | "incompatible" }[];
  minecraft: string | null;
}

export interface Remote {
  source: SourceKind;
  projectId: string;
  versionId: string;
  slug: string | null;
  title: string;
  author: string | null;
  iconUrl: string | null;
  versionNumber: string;
  versionType: "release" | "beta" | "alpha";
  datePublished: string;
  url: string;
  clientSide: string | null;
  serverSide: string | null;
  categories: string[];
  gameVersions: string[];
  loaders: string[];
}

export interface ContentItem {
  fileName: string;
  kind: ContentKind;
  enabled: boolean;
  size: number;
  sha1: string;
  sha512: string;
  fingerprint: number;
  jar: JarMeta | null;
  remote: Remote | null;
}

export interface ContentList {
  items: ContentItem[];
  /** Identification fell back to cached data; this says why. */
  warning: string | null;
  offline: boolean;
}

export interface JobProgress {
  jobId: string;
  done: number;
  total: number;
  label: string;
}

export interface Update {
  source: SourceKind;
  fileName: string;
  kind: ContentKind;
  projectId: string;
  title: string;
  iconUrl: string | null;
  /** The project page, for updates that must be downloaded by hand. */
  url: string;
  currentVersion: string;
  versionId: string;
  versionNumber: string;
  versionType: Channel;
  datePublished: string;
  /** Markdown from the mod author; show as plain text. */
  changelog: string | null;
  /** The author only allows downloads on the source's website. */
  blocked: boolean;
  pinned: boolean;
  channel: Channel | null;
}

export interface UpdateCheck {
  updates: Update[];
  /** Items that could be checked (identified on a source). */
  checked: number;
  /** CurseForge items skipped because no API key is set. */
  skipped: number;
  checkedAt: number;
}

export interface ContentPref {
  pinned: boolean;
  /** Least stable channel for this mod; null follows the global setting. */
  channel: Channel | null;
}

export interface UpdateRequest {
  source: SourceKind;
  kind: ContentKind;
  fileName: string;
  versionId: string;
  title: string;
  currentVersion: string;
}

export interface BatchResult {
  snapshotId: number | null;
  done: number;
  failed: { fileName: string; error: string }[];
}

export interface SnapshotEntry {
  title: string;
  /** Paths relative to the instance folder. */
  old: string | null;
  new: string | null;
  fromVersion: string | null;
  toVersion: string | null;
  rolledBack: boolean;
}

export interface Snapshot {
  id: number;
  instanceId: number;
  createdAt: number;
  label: "update" | "install" | "sync" | "import";
  entries: SnapshotEntry[];
}

export interface UpgradeRow {
  fileName: string;
  kind: ContentKind;
  title: string;
  enabled: boolean;
  identified: boolean;
  currentVersion: string | null;
  targetVersion: string | null;
  targetType: Channel | null;
}

/** A search result or project summary from any source. */
export interface Hit {
  source: SourceKind;
  id: string;
  slug: string;
  title: string;
  description: string;
  author: string;
  iconUrl: string | null;
  downloads: number;
  follows: number | null;
  categories: string[];
  /** Known to run on the client only (CurseForge search doesn't say). */
  clientOnly: boolean;
  url: string;
  kind: ContentKind | null;
}

export interface SearchPage {
  hits: Hit[];
  total: number;
}

export interface ProjectDetails {
  hit: Hit;
  /** Markdown and/or HTML from the author. Render only through <Markdown>. */
  body: string;
  gallery: { url: string; title: string | null }[];
  /** The author only allows downloads on the source's website. */
  blocked: boolean;
}

export interface VersionInfo {
  source: SourceKind;
  id: string;
  projectId: string;
  versionNumber: string;
  versionType: Channel;
  datePublished: string;
  gameVersions: string[];
  loaders: string[];
  fileName: string;
  /** null when the author only allows downloads on the source's website. */
  downloadUrl: string | null;
  /** Inline for Modrinth; fetch CurseForge changelogs with getChangelog. */
  changelog: string | null;
  deps: { projectId: string; versionId: string | null; kind: "required" | "optional" | "incompatible" }[];
}

export interface CategoryInfo {
  id: string;
  name: string;
  header: string;
}

export type Env = "any" | "clientOnly" | "serverOnly";
export const SORTS = ["relevance", "downloads", "follows", "newest", "updated"] as const;
export type Sort = (typeof SORTS)[number];

export interface SearchFilters {
  source: SourceKind;
  query: string;
  kind: ContentKind;
  mcVersion: string | null;
  loader: Loader | null;
  /** Category ids; CurseForge uses only the first. */
  categories: string[];
  /** Modrinth only. */
  env: Env;
  sort: Sort;
  offset: number;
}

export interface InstallRoot {
  source: SourceKind;
  projectId: string;
  versionId: string | null;
}

export interface PlannedInstall {
  source: SourceKind;
  projectId: string;
  title: string;
  iconUrl: string | null;
  kind: ContentKind;
  versionId: string;
  versionNumber: string;
  versionType: Channel;
  fileName: string;
  requiredBy: string | null;
  /** Must be downloaded by hand from this page. */
  manualUrl: string | null;
}

export interface InstallPlan {
  installs: PlannedInstall[];
  optional: {
    source: SourceKind;
    projectId: string;
    title: string;
    iconUrl: string | null;
    wantedBy: string;
  }[];
  warnings: string[];
}

export type SyncMode = "copy" | "mirror" | "smart";
export type ConflictPolicy = "newer" | "source" | "skip" | "ask";

export interface SyncSpec {
  sourceId: number;
  targetIds: number[];
  /** Instance-relative files or folders. */
  paths: string[];
  /** Globs; without a `/` they match the file name. */
  include: string[];
  exclude: string[];
  mode: SyncMode;
  conflict: ConflictPolicy;
}

export type SyncStatus = "added" | "updated" | "conflict" | "deleted" | "unchanged" | "incompatible";

export interface SyncChange {
  path: string;
  status: SyncStatus;
  title: string | null;
  size: number;
  sourceMtime: number | null;
  targetMtime: number | null;
  note: string | null;
  /** Smart sync: the version that will be downloaded. */
  version: string | null;
}

export interface TargetDiff {
  targetId: number;
  changes: SyncChange[];
}

export interface TargetResult {
  targetId: number;
  snapshotId: number | null;
  done: number;
  failed: { fileName: string; error: string }[];
}

export interface SyncProfile {
  id: number;
  name: string;
  spec: SyncSpec;
}

/** The FluxWB account (FluxWB Cloud), signed in through the website. */
export interface CloudUser {
  id: string;
  email: string;
  name: string | null;
  picture: string | null;
}

export interface CloudSession {
  id: string;
  deviceName: string | null;
  lastUsedAt: string | null;
}

/** Someone on the FluxWB social API: only these fields are ever shown about other people. */
export interface SocialPerson {
  id: string;
  username: string | null;
  minecraftName: string | null;
  minecraftUuid: string | null;
}
export interface Presence {
  status: "online" | "in_game" | "offline";
  instance?: string | null;
  mcVersion?: string | null;
  loader?: string | null;
  server?: string | null;
  lastSeen: string | null;
}
export interface Friend extends SocialPerson {
  since: string;
  presence: Presence;
  unread: number;
}
export interface Privacy {
  appearOffline: boolean;
  hideInstance: boolean;
  hideServer: boolean;
  friendRequests: "everyone" | "friends_of_friends" | "nobody";
}
export interface Social {
  me: SocialPerson & { privacy: Privacy };
  friends: Friend[];
  incoming: SocialPerson[];
  outgoing: SocialPerson[];
  blocked: SocialPerson[];
}
export interface SearchHit extends SocialPerson {
  friends: boolean;
  outgoing: boolean;
  incoming: boolean;
}
export interface Message {
  id: string;
  mine: boolean;
  body: string;
  createdAt: string;
}

export type SkinModel = "classic" | "slim";
export interface SkinPalette {
  name: string;
  colors: string[];
}

/** A skin in the Skin Studio library (or history of applied skins). */
export interface SkinEntry {
  id: number;
  name: string;
  model: SkinModel;
  tags: string[];
  kind: "library" | "history";
  createdAt: number;
  /** The normalized 64×64 PNG. */
  dataUrl: string;
}

export interface Cape {
  id: string;
  alias: string;
  url: string;
  active: boolean;
}

export interface Account {
  /** Minecraft UUID without dashes. */
  uuid: string;
  name: string;
  skinUrl: string | null;
  skinVariant: string | null;
  needsLogin: boolean;
  active: boolean;
}

export interface LoginCode {
  jobId: string;
  userCode: string;
  verificationUri: string;
  expiresIn: number;
}

export interface PresetItem {
  source: SourceKind;
  projectId: string;
  title: string;
}

export interface Preset {
  id: number;
  name: string;
  items: PresetItem[];
}

export type ExportFormat = "mrpack" | "json" | "text" | "csv";

export interface ImportResult extends BatchResult {
  instanceId: number;
}

export interface Problem {
  kind: "duplicate" | "missing" | "loader" | "version" | "incompatible";
  title: string;
  files: string[];
  /** The other mod, loader or versions involved. */
  detail: string;
}

export interface LogLine {
  /** Milliseconds since the epoch. */
  at: number;
  level: "info" | "error";
  message: string;
}

export interface Suggestion {
  hit: Hit;
  /** Title of the installed mod that led to it. */
  because: string;
}

export interface Recommendations {
  popular: Hit[];
  updated: Hit[];
  similar: Hit[];
  similarCategories: string[];
  pairings: Suggestion[];
  missing: Suggestion[];
}

export interface GhAsset {
  versionId: string;
  name: string;
  size: number;
  /** GitHub gave a digest, so the download is checked against it. */
  verified: boolean;
}

export interface GhRelease {
  tag: string;
  name: string | null;
  prerelease: boolean;
  publishedAt: string;
  body: string | null;
  url: string;
  assets: GhAsset[];
  /** Version id of the asset FluxWB would install or track. */
  picked: string | null;
}

export interface GhProject {
  repo: string;
  owner: string;
  name: string;
  avatar: string;
  url: string;
  pattern: string | null;
  releases: GhRelease[];
}

export const api = {
  listContent: (instanceId: number, jobId: string, refresh: boolean) =>
    invoke<ContentList>("list_content", { instanceId, jobId, refresh }),
  setContentEnabled: (instanceId: number, kind: ContentKind, fileNames: string[], enabled: boolean) =>
    invoke<null>("set_content_enabled", { instanceId, kind, fileNames, enabled }),
  /** Moves files to the OS trash. */
  trashContent: (instanceId: number, kind: ContentKind, fileNames: string[]) =>
    invoke<null>("trash_content", { instanceId, kind, fileNames }),
  cancelJob: (jobId: string) => invoke<null>("cancel_job", { jobId }),
  checkUpdates: (instanceId: number, jobId: string) =>
    invoke<UpdateCheck>("check_updates", { instanceId, jobId }),
  applyUpdates: (instanceId: number, jobId: string, updates: UpdateRequest[]) =>
    invoke<BatchResult>("apply_updates", { instanceId, jobId, updates }),
  setContentPref: (instanceId: number, projectId: string, pref: ContentPref) =>
    invoke<null>("set_content_pref", { instanceId, projectId, pref }),
  /** Dry run; changes nothing. */
  upgradePreview: (instanceId: number, jobId: string, mcVersion: string) =>
    invoke<UpgradeRow[]>("upgrade_preview", { instanceId, jobId, mcVersion }),
  /** A new, empty FluxWB instance (game files download on first Play or `prepareInstance`). */
  createInstance: (name: string, mcVersion: string, loader: Loader, loaderVersion: string | null) =>
    invoke<Instance>("create_instance", { name, mcVersion, loader, loaderVersion }),
  /** Copies a linked instance into a new FluxWB instance; the original is untouched. */
  convertInstance: (instanceId: number, jobId: string) =>
    invoke<Instance>("convert_instance", { instanceId, jobId }),
  /** Downloads game files, loader and Java without starting the game. */
  prepareInstance: (instanceId: number, jobId: string) =>
    invoke<null>("prepare_instance", { instanceId, jobId }),
  listGameVersions: () => invoke<string[]>("list_game_versions"),
  listSnapshots: (instanceId: number) => invoke<Snapshot[]>("list_snapshots", { instanceId }),
  /** Rolls back one entry, or the whole snapshot when `index` is null. */
  rollbackSnapshot: (id: number, index: number | null) => invoke<null>("rollback_snapshot", { id, index }),
  deleteSnapshot: (id: number) => invoke<null>("delete_snapshot", { id }),
  searchProjects: (filters: SearchFilters) => invoke<SearchPage>("search_projects", { filters }),
  getProject: (source: SourceKind, id: string) => invoke<ProjectDetails>("get_project", { source, id }),
  getProjects: (source: SourceKind, ids: string[]) => invoke<Hit[]>("get_projects", { source, ids }),
  listCategories: (source: SourceKind, kind: ContentKind) =>
    invoke<CategoryInfo[]>("list_categories", { source, kind }),
  /** Newest first; null version and loader list every version. */
  listProjectVersions: (
    source: SourceKind,
    projectId: string,
    kind: ContentKind,
    mcVersion: string | null,
    loader: Loader | null,
  ) => invoke<VersionInfo[]>("list_project_versions", { source, projectId, kind, mcVersion, loader }),
  /** HTML (CurseForge) or markdown (Modrinth). */
  getChangelog: (source: SourceKind, projectId: string, versionId: string) =>
    invoke<string>("get_changelog", { source, projectId, versionId }),
  installPlan: (instanceId: number, jobId: string, roots: InstallRoot[]) =>
    invoke<InstallPlan>("install_plan", { instanceId, jobId, roots }),
  installVersions: (
    instanceId: number,
    jobId: string,
    picks: { source: SourceKind; projectId: string; versionId: string }[],
  ) => invoke<BatchResult>("install_versions", { instanceId, jobId, picks }),
  syncPreview: (jobId: string, spec: SyncSpec) => invoke<TargetDiff[]>("sync_preview", { jobId, spec }),
  /** `overwrite`: per target id, the conflicting paths the user chose to overwrite. */
  syncApply: (jobId: string, spec: SyncSpec, overwrite: Record<number, string[]>) =>
    invoke<TargetResult[]>("sync_apply", { jobId, spec, overwrite }),
  listSyncProfiles: () => invoke<SyncProfile[]>("list_sync_profiles"),
  saveSyncProfile: (name: string, spec: SyncSpec) => invoke<null>("save_sync_profile", { name, spec }),
  deleteSyncProfile: (id: number) => invoke<null>("delete_sync_profile", { id }),
  /** Writes to `path`, which the user picked in a save dialog. */
  exportInstance: (
    instanceId: number,
    jobId: string,
    format: ExportFormat,
    path: string,
    includeConfig: boolean,
  ) => invoke<null>("export_instance", { instanceId, jobId, format, path, includeConfig }),
  /** Into an existing instance (`into`) or a new empty folder (`newDir`). */
  importMrpack: (jobId: string, file: string, into: number | null, newDir: string | null) =>
    invoke<ImportResult>("import_mrpack", { jobId, file, into, newDir }),
  searchModpacks: (query: string, offset = 0) => invoke<Hit[]>("search_modpacks", { query, offset }),
  /** Downloads a Modrinth modpack's newest release into a new FluxWB instance. */
  installModpack: (jobId: string, projectId: string) =>
    invoke<ImportResult>("install_modpack", { jobId, projectId }),
  /** Copies dropped files into the instance (never replacing); recorded in a snapshot. */
  addFiles: (instanceId: number, paths: string[]) => invoke<BatchResult>("add_files", { instanceId, paths }),
  /** Changes whenever content files change, for noticing outside edits. */
  contentStamp: (instanceId: number) => invoke<string>("content_stamp", { instanceId }),
  clearCache: () => invoke<null>("clear_cache"),
  /** From this computer only, so it works offline. */
  cloudAccount: () => invoke<CloudUser | null>("cloud_account"),
  /** Opens the browser; resolves when sign-in finishes there. Cancel with the job. */
  /** `provider` goes straight to that sign-in method on the website. */
  cloudSignIn: (jobId: string, provider: "microsoft" | null = null) =>
    invoke<CloudUser>("cloud_sign_in", { jobId, provider }),
  cloudSessions: () => invoke<CloudSession[]>("cloud_sessions"),
  cloudRevokeSession: (id: string) => invoke<null>("cloud_revoke_session", { id }),
  cloudSignOut: () => invoke<null>("cloud_sign_out"),
  /** The FluxWB social API as the signed-in user; `path` is under /api/v1. */
  cloudApi: <T>(method: "GET" | "POST" | "PUT" | "DELETE", path: string, body?: unknown) =>
    invoke<T>("cloud_api", { method, path: `/api/v1${path}`, body: body ?? null }),
  /** Downloads what's missing, then starts the game with the active account. */
  launchInstance: (instanceId: number, jobId: string, quickPlay: QuickPlay | null = null) =>
    invoke<null>("launch_instance", { instanceId, jobId, quickPlay }),
  listWorlds: (instanceId: number) => invoke<World[]>("list_worlds", { instanceId }),
  listBackups: (instanceId: number, folder: string) =>
    invoke<WorldBackup[]>("list_backups", { instanceId, folder }),
  backupWorld: (instanceId: number, folder: string, jobId: string) =>
    invoke<null>("backup_world", { instanceId, folder, jobId }),
  deleteBackup: (instanceId: number, folder: string, file: string) =>
    invoke<null>("delete_backup", { instanceId, folder, file }),
  restoreBackup: (instanceId: number, folder: string, file: string, jobId: string) =>
    invoke<null>("restore_backup", { instanceId, folder, file, jobId }),
  exportWorld: (instanceId: number, folder: string, path: string, jobId: string) =>
    invoke<null>("export_world", { instanceId, folder, path, jobId }),
  importWorld: (instanceId: number, path: string, jobId: string) =>
    invoke<string>("import_world", { instanceId, path, jobId }),
  duplicateWorld: (instanceId: number, folder: string) =>
    invoke<string>("duplicate_world", { instanceId, folder }),
  deleteWorld: (instanceId: number, folder: string) => invoke<null>("delete_world", { instanceId, folder }),
  listDatapacks: (instanceId: number, folder: string) =>
    invoke<Datapack[]>("list_datapacks", { instanceId, folder }),
  setDatapackEnabled: (instanceId: number, folder: string, file: string, enabled: boolean) =>
    invoke<null>("set_datapack_enabled", { instanceId, folder, file, enabled }),
  removeDatapack: (instanceId: number, folder: string, file: string) =>
    invoke<null>("remove_datapack", { instanceId, folder, file }),
  addDatapacks: (instanceId: number, folder: string, paths: string[]) =>
    invoke<null>("add_datapacks", { instanceId, folder, paths }),
  searchDatapacks: (query: string, mcVersion: string | null, offset = 0) =>
    invoke<Hit[]>("search_datapacks", { query, mcVersion, offset }),
  installDatapack: (instanceId: number, folder: string, projectId: string, jobId: string) =>
    invoke<string>("install_datapack", { instanceId, folder, projectId, jobId }),
  listServers: (instanceId: number) => invoke<Server[]>("list_servers", { instanceId }),
  saveServers: (instanceId: number, list: ServerEdit[]) => invoke<null>("save_servers", { instanceId, list }),
  pingServer: (address: string) => invoke<ServerStatus>("ping_server", { address }),
  listFavoriteServers: () => invoke<Favorite[]>("list_favorite_servers"),
  setFavoriteServer: (instanceId: number, name: string, address: string, favorite: boolean) =>
    invoke<null>("set_favorite_server", { instanceId, name, address, favorite }),
  minecraftNews: () => invoke<NewsItem[]>("minecraft_news"),
  listScreenshots: () => invoke<Screenshot[]>("list_screenshots"),
  trashScreenshot: (instanceId: number, fileName: string) =>
    invoke<null>("trash_screenshot", { instanceId, fileName }),
  /** One version's patch notes as HTML; show it through `Markdown`, which sanitizes. */
  patchNotes: (id: string) => invoke<string>("patch_notes", { id }),
  /** Development builds only: Minecraft's demo mode with no account, to test launching. */
  launchDemo: (instanceId: number, jobId: string) => invoke<null>("launch_demo", { instanceId, jobId }),
  stopInstance: (instanceId: number) => invoke<null>("stop_instance", { instanceId }),
  runningInstances: () => invoke<number[]>("running_instances"),
  instanceOptions: (instanceId: number) => invoke<LaunchOptions>("instance_options", { instanceId }),
  saveInstanceOptions: (instanceId: number, options: LaunchOptions) =>
    invoke<LaunchOptions>("save_instance_options", { instanceId, options }),
  systemMemoryMb: () => invoke<number>("system_memory_mb"),
  listSkins: () => invoke<SkinEntry[]>("list_skins"),
  importSkinFile: (path: string, model: SkinModel) => invoke<SkinEntry>("import_skin_file", { path, model }),
  importSkinUrl: (url: string, model: SkinModel) => invoke<SkinEntry>("import_skin_url", { url, model }),
  /** Any player's current skin, read from Mojang's public profile. */
  importSkinPlayer: (name: string) => invoke<SkinEntry>("import_skin_player", { name }),
  updateSkin: (id: number, name: string, model: SkinModel, tags: string[]) =>
    invoke<SkinEntry>("update_skin", { id, name, model, tags }),
  deleteSkin: (id: number) => invoke<null>("delete_skin", { id }),
  /** Uploads to the active Minecraft account and keeps it in the history. */
  applySkin: (id: number) => invoke<null>("apply_skin", { id }),
  resetSkin: () => invoke<null>("reset_skin"),
  accountCapes: () => invoke<Cape[]>("account_capes"),
  /** null hides the cape. */
  setCape: (id: string | null) => invoke<Cape[]>("set_cape", { id }),
  saveRender: (path: string, dataUrl: string) => invoke<null>("save_render", { path, dataUrl }),
  /** Saves the pixel editor's image over library skin `id`, or as a new skin when id is null. */
  saveSkinEdit: (id: number | null, name: string, model: SkinModel, dataUrl: string) =>
    invoke<SkinEntry>("save_skin_edit", { id, name, model, dataUrl }),
  skinPalettes: () => invoke<SkinPalette[]>("skin_palettes"),
  saveSkinPalettes: (palettes: SkinPalette[]) => invoke<SkinPalette[]>("save_skin_palettes", { palettes }),
  listAccounts: () => invoke<Account[]>("list_accounts"),
  /** Emits `account-login-code` with the code to show; resolves when sign-in finishes. */
  addAccount: (jobId: string) => invoke<Account>("add_account", { jobId }),
  checkAccount: (uuid: string) => invoke<Account>("check_account", { uuid }),
  setActiveAccount: (uuid: string) => invoke<null>("set_active_account", { uuid }),
  removeAccount: (uuid: string) => invoke<null>("remove_account", { uuid }),
  listPresets: () => invoke<Preset[]>("list_presets"),
  savePreset: (name: string, items: PresetItem[]) => invoke<null>("save_preset", { name, items }),
  deletePreset: (id: number) => invoke<null>("delete_preset", { id }),
  listProblems: (instanceId: number, jobId: string) =>
    invoke<Problem[]>("list_problems", { instanceId, jobId }),
  getLogs: () => invoke<LogLine[]>("get_logs"),
  /** Version, platform, settings (never keys) and recent log lines for bug reports. */
  debugInfo: () => invoke<string>("debug_info"),
  recommendations: (instanceId: number, jobId: string, kind: ContentKind) =>
    invoke<Recommendations>("recommendations", { instanceId, jobId, kind }),
  /** `pattern` null uses the one saved for the repo in this instance. */
  githubReleases: (instanceId: number, url: string, pattern: string | null) =>
    invoke<GhProject>("github_releases", { instanceId, url, pattern }),
  /** An empty pattern clears it. */
  setGithubPattern: (instanceId: number, repo: string, pattern: string) =>
    invoke<null>("set_github_pattern", { instanceId, repo, pattern }),
  githubLink: (instanceId: number, fileName: string, url: string, pattern: string) =>
    invoke<null>("github_link", { instanceId, fileName, url, pattern }),
  githubUnlink: (sha1: string) => invoke<null>("github_unlink", { sha1 }),
  listInstances: () => invoke<Instance[]>("list_instances"),
  scanInstances: () => invoke<FoundInstance[]>("scan_instances"),
  addInstance: (path: string) => invoke<Instance>("add_instance", { path }),
  updateInstance: (id: number, edit: InstanceEdit) => invoke<Instance>("update_instance", { id, edit }),
  redetectInstance: (id: number) => invoke<Instance>("redetect_instance", { id }),
  /** An image file as the instance's icon, or null for the launcher's own. */
  setInstanceIcon: (id: number, path: string | null) => invoke<Instance>("set_instance_icon", { id, path }),
  listLoaderVersions: (loader: Loader, mcVersion: string) =>
    invoke<LoaderVersion[]>("list_loader_versions", { loader, mcVersion }),
  /** Forgets the instance; never touches its files. */
  removeInstance: (id: number) => invoke<null>("remove_instance", { id }),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  secretStatus: () => invoke<SecretStatus>("secret_status"),
  setSecret: (name: SecretName, value: string) => invoke<null>("set_secret", { name, value }),
  clearSecret: (name: SecretName) => invoke<null>("clear_secret", { name }),
  getDataDir: () => invoke<DataDir>("get_data_dir"),
  /** Restarts the app on success. `null` moves back to the default folder. */
  moveDataDir: (path: string | null) => invoke<null>("move_data_dir", { path }),
};
