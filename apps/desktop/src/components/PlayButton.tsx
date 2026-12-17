import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { Play, Square } from "lucide-react";
import { api, type Instance } from "../lib/api";
import { t } from "../lib/i18n";
import { useGame } from "../hooks/useGame";
import { useJobProgress } from "../hooks/useContent";
import { useUi } from "../store";
import { Button } from "./ui";

/** Play (downloading what's missing first) or Stop for the selected instance. */
export function PlayButton({ instance }: { instance: Instance }) {
  const running = useGame((s) => s.running.has(instance.id));
  const { selectInstance, setView } = useUi();
  const [jobId, setJobId] = useState<string | null>(null);
  const progress = useJobProgress(jobId);
  const play = useMutation({
    mutationFn: async (demo: boolean) => {
      const id = crypto.randomUUID();
      setJobId(id);
      try {
        await (demo ? api.launchDemo : api.launchInstance)(instance.id, id);
      } finally {
        setJobId(null);
      }
    },
    onSuccess: () => {
      selectInstance(instance.id);
      setView("console");
    },
  });
  const stop = useMutation({ mutationFn: () => api.stopInstance(instance.id) });
  const error = play.error && !String(play.error).includes("Cancelled") ? String(play.error) : null;

  if (running) {
    return (
      <Button variant="danger" className="shrink-0" onClick={() => stop.mutate()} disabled={stop.isPending}>
        <Square className="mr-1.5 inline size-3.5" aria-hidden />
        {t("play.stop")}
      </Button>
    );
  }
  return (
    <div className="flex min-w-0 items-center gap-2">
      {jobId ? (
        <>
          <span className="truncate text-xs text-muted">
            {progress?.label || t("play.preparing")}
            {progress && progress.total > 0 ? ` · ${progress.done}/${progress.total}` : ""}
          </span>
          <Button className="shrink-0" onClick={() => void api.cancelJob(jobId)}>
            {t("action.cancel")}
          </Button>
        </>
      ) : (
        <>
          <Button variant="primary" className="shrink-0" onClick={() => play.mutate(false)}>
            <Play className="mr-1.5 inline size-3.5" aria-hidden />
            {t("play.play")}
          </Button>
          {import.meta.env.DEV && (
            <Button className="shrink-0" title={t("play.demo.hint")} onClick={() => play.mutate(true)}>
              {t("play.demo")}
            </Button>
          )}
        </>
      )}
      {error && (
        <span className="max-w-72 truncate text-xs text-danger" title={error}>
          {error}
        </span>
      )}
    </div>
  );
}
