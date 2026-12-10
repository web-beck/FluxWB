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

export const api = {
  listContent: (instanceId: number, jobId: string, refresh: boolean) =>
    invoke<ContentList>("list_content", { instanceId, jobId, refresh }),
  setContentEnabled: (instanceId: number, kind: ContentKind, fileNames: string[], enabled: boolean) =>
    invoke<null>("set_content_enabled", { instanceId, kind, fileNames, enabled }),
  /** Moves files to the OS trash. */
  trashContent: (instanceId: number, kind: ContentKind, fileNames: string[]) =>
    invoke<null>("trash_content", { instanceId, kind, fileNames }),
  cancelJob: (jobId: string) => invoke<null>("cancel_job", { jobId }),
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
