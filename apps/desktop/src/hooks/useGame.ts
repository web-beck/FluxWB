import { useEffect } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { api, type Crash } from "../lib/api";

export interface GameLine {
  line: string;
  stderr: boolean;
}

const MAX_LINES = 5000;

/** Running games and their console output, by instance. Output survives tab switches. */
export const useGame = create<{
  running: Set<number>;
  logs: Record<number, GameLine[]>;
  /** The last crash per instance, and the instance whose crash helper is open. */
  crashes: Record<number, Crash | undefined>;
  crashOpen: number | null;
}>(() => ({
  running: new Set(),
  logs: {},
  crashes: {},
  crashOpen: null,
}));

/** Listens to the game's output and state once, for the whole app. */
export function useGameEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    void api.runningInstances().then((ids) => useGame.setState({ running: new Set(ids) }));
    const offLog = listen<{ instanceId: number; line: string; stderr: boolean }>("game-log", (e) => {
      const { instanceId, line, stderr } = e.payload;
      useGame.setState((s) => {
        const prev = s.logs[instanceId] ?? [];
        const next = prev.length >= MAX_LINES ? prev.slice(prev.length - MAX_LINES + 1) : prev.slice();
        next.push({ line, stderr });
        return { logs: { ...s.logs, [instanceId]: next } };
      });
    });
    const offState = listen<{
      instanceId: number;
      running: boolean;
      exitCode: number | null;
      crash: Crash | null;
    }>("game-state", (e) => {
      const { instanceId, running, exitCode, crash } = e.payload;
      // Playtime and "last played" change on every start and exit.
      void qc.invalidateQueries({ queryKey: ["instances"] });
      useGame.setState((s) => {
        const next = new Set(s.running);
        if (running) next.add(instanceId);
        else next.delete(instanceId);
        const logs = { ...s.logs };
        // Earlier output stays (e.g. a pre-launch command's), with a marker between runs.
        const marker = running
          ? { line: "— Game started —", stderr: false }
          : { line: `— Game exited (code ${exitCode ?? "?"}) —`, stderr: exitCode !== 0 };
        logs[instanceId] = [...(logs[instanceId] ?? []), marker].slice(-MAX_LINES);
        const crashes = { ...s.crashes };
        // A new run clears the last crash; a crash replaces it.
        if (running) crashes[instanceId] = undefined;
        if (crash) crashes[instanceId] = crash;
        return { running: next, logs, crashes, crashOpen: crash ? instanceId : s.crashOpen };
      });
    });
    return () => {
      void offLog.then((f) => f());
      void offState.then((f) => f());
    };
  }, [qc]);
}
