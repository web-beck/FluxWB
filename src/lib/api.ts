import { invoke } from "@tauri-apps/api/core";

// Mirrors the Rust command types in src-tauri/src.
export type Theme = "dark" | "light";
export type Channel = "release" | "beta" | "alpha";

export interface Settings {
  theme: Theme;
  downloadConcurrency: number;
  allowedChannels: Channel[];
  autoCheckOnLaunch: boolean;
  autoCheckHours: number;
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
  "modrinth" | "prism" | "curseforge" | "atlauncher" | "gdlauncher" | "vanilla" | "manual";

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
  /** The folder no longer exists. */
  missing: boolean;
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
  fileName: string;
  kind: ContentKind;
  projectId: string;
  title: string;
  iconUrl: string | null;
  currentVersion: string;
  versionId: string;
  versionNumber: string;
  versionType: Channel;
  datePublished: string;
  /** Markdown from the mod author; show as plain text. */
  changelog: string | null;
  pinned: boolean;
  channel: Channel | null;
}

export interface UpdateCheck {
  updates: Update[];
  /** Items that could be checked (known on Modrinth). */
  checked: number;
  checkedAt: number;
}

export interface ContentPref {
  pinned: boolean;
  /** Least stable channel for this mod; null follows the global setting. */
  channel: Channel | null;
}

export interface UpdateRequest {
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
  label: "update" | "install";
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

// Raw Modrinth objects keep Modrinth's snake_case field names.
export interface SearchHit {
  project_id: string;
  slug: string;
  title: string;
  description: string;
  author: string;
  icon_url: string | null;
  downloads: number;
  follows: number;
  categories: string[];
  client_side: string;
  server_side: string;
  project_type: string;
  date_modified: string;
}

export interface SearchResults {
  hits: SearchHit[];
  offset: number;
  limit: number;
  total_hits: number;
}

export interface ModrinthProject {
  id: string;
  slug: string;
  title: string;
  description: string;
  icon_url: string | null;
  client_side: string;
  server_side: string;
  project_type: string;
  categories: string[];
  downloads: number;
  follows: number;
  updated: string;
  /** Markdown with embedded HTML, written by the author. Render only through <Markdown>. */
  body: string;
  gallery: { url: string; title: string | null }[];
  game_versions: string[];
  loaders: string[];
}

export interface ModrinthVersion {
  id: string;
  project_id: string;
  name: string;
  version_number: string;
  version_type: Channel;
  date_published: string;
  changelog: string | null;
  game_versions: string[];
  loaders: string[];
  files: { url: string; filename: string; primary: boolean; size: number }[];
  dependencies: {
    version_id: string | null;
    project_id: string | null;
    file_name: string | null;
    dependency_type: "required" | "optional" | "incompatible" | "embedded";
  }[];
}

export interface CategoryTag {
  name: string;
  project_type: string;
  header: string;
}

export type Env = "any" | "clientOnly" | "serverOnly";
export const SORTS = ["relevance", "downloads", "follows", "newest", "updated"] as const;
export type Sort = (typeof SORTS)[number];

export interface SearchFilters {
  query: string;
  kind: ContentKind;
  mcVersion: string | null;
  loader: Loader | null;
  categories: string[];
  env: Env;
  sort: Sort;
  offset: number;
}

export interface InstallRoot {
  projectId: string;
  versionId: string | null;
}

export interface PlannedInstall {
  projectId: string;
  title: string;
  iconUrl: string | null;
  kind: ContentKind;
  versionId: string;
  versionNumber: string;
  versionType: Channel;
  fileName: string;
  requiredBy: string | null;
}

export interface InstallPlan {
  installs: PlannedInstall[];
  optional: { projectId: string; title: string; iconUrl: string | null; wantedBy: string }[];
  warnings: string[];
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
  listGameVersions: () => invoke<string[]>("list_game_versions"),
  listSnapshots: (instanceId: number) => invoke<Snapshot[]>("list_snapshots", { instanceId }),
  /** Rolls back one entry, or the whole snapshot when `index` is null. */
  rollbackSnapshot: (id: number, index: number | null) => invoke<null>("rollback_snapshot", { id, index }),
  deleteSnapshot: (id: number) => invoke<null>("delete_snapshot", { id }),
  searchProjects: (filters: SearchFilters) => invoke<SearchResults>("search_projects", { filters }),
  getProject: (id: string) => invoke<ModrinthProject>("get_project", { id }),
  getProjects: (ids: string[]) => invoke<ModrinthProject[]>("get_projects", { ids }),
  listCategories: (kind: ContentKind) => invoke<CategoryTag[]>("list_categories", { kind }),
  /** Newest first; null version and loader list every version. */
  listProjectVersions: (
    projectId: string,
    kind: ContentKind,
    mcVersion: string | null,
    loader: Loader | null,
  ) => invoke<ModrinthVersion[]>("list_project_versions", { projectId, kind, mcVersion, loader }),
  installPlan: (instanceId: number, jobId: string, roots: InstallRoot[]) =>
    invoke<InstallPlan>("install_plan", { instanceId, jobId, roots }),
  installVersions: (instanceId: number, jobId: string, versionIds: string[]) =>
    invoke<BatchResult>("install_versions", { instanceId, jobId, versionIds }),
  listInstances: () => invoke<Instance[]>("list_instances"),
  scanInstances: () => invoke<FoundInstance[]>("scan_instances"),
  addInstance: (path: string) => invoke<Instance>("add_instance", { path }),
  updateInstance: (id: number, edit: InstanceEdit) => invoke<Instance>("update_instance", { id, edit }),
  redetectInstance: (id: number) => invoke<Instance>("redetect_instance", { id }),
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
