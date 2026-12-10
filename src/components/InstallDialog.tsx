import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type BatchResult, type InstallRoot, type Instance } from "../lib/api";
import { t } from "../lib/i18n";
import { useJobProgress } from "../hooks/useContent";
import { Modal } from "./Modal";
import { Button, ErrorText, InstanceIcon, Progress } from "./ui";

/** Shows what installing `roots` involves (dependencies, conflicts) and installs on confirm. */
export function InstallDialog({
  instance,
  roots,
  onClose,
}: {
  instance: Instance;
  roots: InstallRoot[] | null;
  onClose: () => void;
}) {
  return (
    <Modal open={roots !== null} onClose={onClose} title={t("install.title")}>
      {roots && <Plan instance={instance} roots={roots} onClose={onClose} />}
    </Modal>
  );
}

function Plan({
  instance,
  roots,
  onClose,
}: {
  instance: Instance;
  roots: InstallRoot[];
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const [extra, setExtra] = useState<string[]>([]);
  const [jobId, setJobId] = useState<string | null>(null);
  const progress = useJobProgress(jobId);
  const [result, setResult] = useState<BatchResult | null>(null);

  const all = [...roots, ...extra.map((projectId) => ({ projectId, versionId: null }))];
  const plan = useQuery({
    queryKey: ["installPlan", instance.id, all],
    queryFn: async () => {
      const id = crypto.randomUUID();
      setJobId(id);
      try {
        return await api.installPlan(instance.id, id, all);
      } finally {
        setJobId(null);
      }
    },
    placeholderData: (prev) => prev,
    retry: false,
  });

  const install = useMutation({
    mutationFn: async (versionIds: string[]) => {
      const id = crypto.randomUUID();
      setJobId(id);
      try {
        return await api.installVersions(instance.id, id, versionIds);
      } finally {
        setJobId(null);
      }
    },
    onSuccess: (res) => {
      void qc.invalidateQueries({ queryKey: ["content", instance.id] });
      void qc.invalidateQueries({ queryKey: ["snapshots", instance.id] });
      if (res.failed.length === 0) onClose();
      else setResult(res);
    },
  });

  const data = plan.data;
  // A ticked optional dep becomes a root, so it moves from `optional` into `installs`; keep its box.
  const options = [
    ...(data?.installs ?? [])
      .filter((i) => extra.includes(i.projectId))
      .map((i) => ({ projectId: i.projectId, title: i.title, wantedBy: null as string | null })),
    ...(data?.optional ?? []),
  ];
  const busy = plan.isFetching || install.isPending;

  return (
    <div className="space-y-4 text-sm">
      {busy && (
        <Progress
          done={progress?.done ?? 0}
          total={progress?.total ?? 0}
          label={progress?.label || t(install.isPending ? "updates.downloading" : "install.resolving")}
          onCancel={progress ? () => void api.cancelJob(progress.jobId) : undefined}
        />
      )}
      {(plan.error ?? install.error) && <ErrorText>{String(plan.error ?? install.error)}</ErrorText>}

      {data && (
        <>
          {data.installs.length === 0 && <p className="text-muted">{t("install.nothing")}</p>}
          <ul className="max-h-60 space-y-2 overflow-y-auto">
            {data.installs.map((i) => (
              <li key={i.projectId} className="flex items-center gap-3">
                <InstanceIcon name={i.title} url={i.iconUrl} size="size-8" />
                <div className="min-w-0">
                  <div className="truncate font-medium">{i.title}</div>
                  <div className="truncate text-xs text-muted">
                    {i.versionNumber}
                    {i.requiredBy && ` · ${t("install.requiredBy", { name: i.requiredBy })}`}
                  </div>
                </div>
              </li>
            ))}
          </ul>
          {options.length > 0 && (
            <fieldset className="space-y-1.5">
              <legend className="mb-1 text-xs font-medium text-muted">{t("install.optional")}</legend>
              {options.map((o) => (
                <label key={o.projectId} className="flex items-center gap-2 text-xs">
                  <input
                    type="checkbox"
                    className="size-4 accent-accent"
                    checked={extra.includes(o.projectId)}
                    disabled={busy}
                    onChange={(e) =>
                      setExtra((x) =>
                        e.target.checked ? [...x, o.projectId] : x.filter((p) => p !== o.projectId),
                      )
                    }
                  />
                  {o.title}
                  {o.wantedBy && (
                    <span className="text-muted">({t("install.wantedBy", { name: o.wantedBy })})</span>
                  )}
                </label>
              ))}
            </fieldset>
          )}
          {data.warnings.length > 0 && (
            <ul className="space-y-1 rounded-md bg-raised p-3 text-xs">
              {data.warnings.map((w) => (
                <li key={w}>⚠ {w}</li>
              ))}
            </ul>
          )}
        </>
      )}

      {result && (
        <div className="space-y-1 text-xs">
          <p>{t("updates.done", { n: result.done })}</p>
          {result.failed.map((f) => (
            <p key={f.fileName} className="text-danger">
              {f.fileName}: {f.error}
            </p>
          ))}
        </div>
      )}

      <div className="flex justify-end gap-2">
        <Button onClick={onClose}>{t(result ? "action.close" : "action.cancel")}</Button>
        {!result && (
          <Button
            variant="primary"
            disabled={busy || !data?.installs.length}
            onClick={() => data && install.mutate(data.installs.map((i) => i.versionId))}
          >
            {t("install.confirm", { n: data?.installs.length ?? 0 })}
          </Button>
        )}
      </div>
    </div>
  );
}
