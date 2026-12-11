import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { api, type ContentItem, type ContentList, type JobProgress } from "../lib/api";
import { t } from "../lib/i18n";

/** Live progress for one job id, from the backend's `job-progress` events. */
export function useJobProgress(jobId: string | null) {
  const [progress, setProgress] = useState<JobProgress | null>(null);
  useEffect(() => {
    if (!jobId) return;
    const off = listen<JobProgress>("job-progress", (e) => {
      if (e.payload.jobId === jobId) setProgress(e.payload);
    });
    return () => {
      off.then((f) => f());
    };
  }, [jobId]);
  // Events from an earlier job are ignored rather than cleared.
  return progress?.jobId === jobId ? progress : null;
}

/** Runs a long backend call with a fresh job id, exposing its live progress. */
export function useJob() {
  const [jobId, setJobId] = useState<string | null>(null);
  const progress = useJobProgress(jobId);
  const run = async <T>(f: (id: string) => Promise<T>) => {
    const id = crypto.randomUUID();
    setJobId(id);
    try {
      return await f(id);
    } finally {
      setJobId(null);
    }
  };
  return { jobId, progress, run };
}

/** The instance's content, plus a refresh that re-asks the content sources. */
export function useContent(instanceId: number) {
  const qc = useQueryClient();
  const [jobId, setJobId] = useState<string | null>(null);
  const key = ["content", instanceId];

  const run = async (refresh: boolean) => {
    const id = crypto.randomUUID();
    setJobId(id);
    try {
      const list = await api.listContent(instanceId, id, refresh);
      // Version or loader may have been filled in from the mods.
      void qc.invalidateQueries({ queryKey: ["instances"] });
      return list;
    } finally {
      setJobId(null);
    }
  };

  const query = useQuery({ queryKey: key, queryFn: () => run(false) });
  const refresh = useMutation({
    mutationFn: () => run(true),
    onSuccess: (list) => qc.setQueryData(key, list),
  });
  const cancel = () => jobId && api.cancelJob(jobId);

  return { query, refresh, jobId, cancel };
}

export function displayName(i: ContentItem): string {
  return i.remote?.title ?? i.jar?.name ?? i.fileName;
}

export function author(i: ContentItem): string {
  return i.remote?.author ?? i.jar?.authors.join(", ") ?? "";
}

export function versionLabel(i: ContentItem): string {
  return i.remote?.versionNumber ?? i.jar?.version ?? "";
}

/** Updates the cached list in place after a local change, instead of rescanning. */
export function usePatchContent(instanceId: number) {
  const qc = useQueryClient();
  return (fn: (items: ContentItem[]) => ContentItem[]) =>
    qc.setQueryData<ContentList>(["content", instanceId], (old) => old && { ...old, items: fn(old.items) });
}

export const sourceLabel = (i: ContentItem) =>
  i.remote ? t(`source.${i.remote.source}`) : t("source.unknown");
