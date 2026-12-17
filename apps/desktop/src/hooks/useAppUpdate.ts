import { useEffect } from "react";
import { create } from "zustand";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";

type Status = "idle" | "checking" | "downloading" | "ready" | "latest" | "error";

/**
 * FluxWB's own updates, from the latest GitHub release. A newer signed version downloads in the
 * background; installing it restarts the app, so that waits for the user.
 */
export const useAppUpdate = create<{
  status: Status;
  update: Update | null;
  done: number;
  total: number;
  error: string | null;
}>(() => ({ status: "idle", update: null, done: 0, total: 0, error: null }));

let running = false;
export async function checkForUpdate(): Promise<void> {
  // One check at a time, and a downloaded update stays until it's installed.
  if (running || useAppUpdate.getState().status === "ready") return;
  running = true;
  useAppUpdate.setState({ status: "checking", error: null });
  try {
    const update = await check();
    if (!update) return void useAppUpdate.setState({ status: "latest" });
    useAppUpdate.setState({ status: "downloading", update, done: 0, total: 0 });
    await update.download((e) => {
      if (e.event === "Started") useAppUpdate.setState({ total: e.data.contentLength ?? 0 });
      if (e.event === "Progress") useAppUpdate.setState((s) => ({ done: s.done + e.data.chunkLength }));
    });
    useAppUpdate.setState({ status: "ready" });
  } catch (e) {
    useAppUpdate.setState({ status: "error", error: String(e) });
  } finally {
    running = false;
  }
}

export async function installUpdate(): Promise<void> {
  const update = useAppUpdate.getState().update;
  if (!update) return;
  try {
    await update.install();
    await relaunch();
  } catch (e) {
    useAppUpdate.setState({ status: "error", error: String(e) });
  }
}

const EVERY_MS = 6 * 60 * 60 * 1000;

/** Checks at startup and every 6 hours, in built apps only (dev builds have no releases). */
export function useAutoAppUpdate() {
  useEffect(() => {
    if (!import.meta.env.PROD) return;
    void checkForUpdate();
    const id = setInterval(() => void checkForUpdate(), EVERY_MS);
    return () => clearInterval(id);
  }, []);
}
