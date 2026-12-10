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

export const api = {
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  secretStatus: () => invoke<SecretStatus>("secret_status"),
  setSecret: (name: SecretName, value: string) => invoke<null>("set_secret", { name, value }),
  clearSecret: (name: SecretName) => invoke<null>("clear_secret", { name }),
  getDataDir: () => invoke<DataDir>("get_data_dir"),
  /** Restarts the app on success. `null` moves back to the default folder. */
  moveDataDir: (path: string | null) => invoke<null>("move_data_dir", { path }),
};
