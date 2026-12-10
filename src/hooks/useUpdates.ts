import { useEffect, useRef } from "react";
import { queryOptions, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { create } from "zustand";
import { api, type Instance } from "../lib/api";
import { useSettings } from "./useSettings";
import { useInstances } from "./useInstances";

/** Job ids of running update checks, by instance, so any screen can show their progress. */
const useRunning = create<{ jobs: Record<number, string> }>(() => ({ jobs: {} }));

async function check(instanceId: number) {
  const jobId = crypto.randomUUID();
  useRunning.setState((s) => ({ jobs: { ...s.jobs, [instanceId]: jobId } }));
  try {
    return await api.checkUpdates(instanceId, jobId);
  } finally {
    useRunning.setState((s) => ({
      jobs: Object.fromEntries(Object.entries(s.jobs).filter(([k]) => Number(k) !== instanceId)),
    }));
  }
}

/** The last update check for an instance. Runs only when asked (button, launch, schedule). */
export const updatesQuery = (instanceId: number) =>
  queryOptions({
    queryKey: ["updates", instanceId],
    queryFn: () => check(instanceId),
    enabled: false,
    staleTime: Infinity,
    gcTime: Infinity,
    retry: false,
  });

export function useUpdates(instanceId: number) {
  const query = useQuery(updatesQuery(instanceId));
  const jobId = useRunning((s) => s.jobs[instanceId] ?? null);
  return { query, jobId };
}

/** Number of updates waiting (not pinned) from the last check, or 0 if never checked. */
export function usePendingCount(instanceId: number) {
  const { data } = useQuery(updatesQuery(instanceId));
  return data?.updates.filter((u) => !u.pinned).length ?? 0;
}

let checkingAll = false;

/** Checks every instance one after another; one failing doesn't stop the rest. */
export async function checkAll(qc: QueryClient, instances: Instance[]) {
  if (checkingAll) return;
  checkingAll = true;
  try {
    for (const i of instances.filter((i) => !i.missing)) {
      await qc.fetchQuery({ ...updatesQuery(i.id), staleTime: 0 }).catch(() => undefined);
    }
  } finally {
    checkingAll = false;
  }
}

/** Checks all instances on launch and on the schedule from Settings. */
export function useAutoCheck() {
  const qc = useQueryClient();
  const settings = useSettings().data;
  const instances = useInstances().data;
  const launched = useRef(false);
  const latest = useRef(instances);

  useEffect(() => {
    latest.current = instances;
  }, [instances]);

  useEffect(() => {
    if (!settings || !instances || launched.current) return;
    launched.current = true;
    if (settings.autoCheckOnLaunch) void checkAll(qc, instances);
  }, [settings, instances, qc]);

  const hours = settings?.autoCheckHours ?? 0;
  useEffect(() => {
    if (!hours) return;
    const timer = setInterval(() => void checkAll(qc, latest.current ?? []), hours * 3_600_000);
    return () => clearInterval(timer);
  }, [hours, qc]);
}
