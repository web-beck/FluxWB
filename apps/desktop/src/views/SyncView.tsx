import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ask } from "../components/ConfirmDialog";
import {
  api,
  type ConflictPolicy,
  type Instance,
  type SyncChange,
  type SyncMode,
  type SyncSpec,
  type SyncStatus,
  type TargetDiff,
  type TargetResult,
} from "../lib/api";
import { t, type MessageKey } from "../lib/i18n";
import { useInstances } from "../hooks/useInstances";
import { useJobProgress } from "../hooks/useContent";
import { useUi } from "../store";
import { Button, ErrorText, Progress, inputClass } from "../components/ui";

const PATHS = ["mods", "config", "resourcepacks", "shaderpacks", "options.txt", "servers.dat", "saves"];
const MODES: SyncMode[] = ["copy", "mirror", "smart"];
const POLICIES: ConflictPolicy[] = ["newer", "source", "skip", "ask"];
const ORDER: SyncStatus[] = ["added", "updated", "conflict", "deleted", "incompatible", "unchanged"];
const lines = (s: string) =>
  s
    .split(/\r?\n|,/)
    .map((x) => x.trim())
    .filter(Boolean);

/** Mirrors the backend's rule for which changes a sync carries out. */
function applies(c: SyncChange, policy: ConflictPolicy, overwrite: Set<string>) {
  if (c.status === "added" || c.status === "deleted") return true;
  if (c.status === "updated") return policy !== "skip";
  if (c.status === "conflict") return policy === "source" || (policy === "ask" && overwrite.has(c.path));
  return false;
}

export function SyncView({ instance }: { instance: Instance }) {
  const qc = useQueryClient();
  const instances = useInstances().data ?? [];
  const { selectInstance, setView } = useUi();
  const [sourceId, setSourceId] = useState(instance.id);
  const [targets, setTargets] = useState<number[]>([]);
  const [paths, setPaths] = useState<string[]>(["mods", "config"]);
  const [custom, setCustom] = useState("");
  const [include, setInclude] = useState("");
  const [exclude, setExclude] = useState("");
  const [mode, setMode] = useState<SyncMode>("copy");
  const [conflict, setConflict] = useState<ConflictPolicy>("newer");
  const [profileName, setProfileName] = useState("");
  const [overwrite, setOverwrite] = useState<Record<number, Set<string>>>({});
  const [jobId, setJobId] = useState<string | null>(null);
  const progress = useJobProgress(jobId);

  const spec: SyncSpec = {
    sourceId,
    targetIds: targets.filter((id) => id !== sourceId),
    paths: [...paths, ...lines(custom)],
    include: lines(include),
    exclude: lines(exclude),
    mode,
    conflict,
  };
  const specKey = JSON.stringify(spec);

  const profiles = useQuery({ queryKey: ["syncProfiles"], queryFn: api.listSyncProfiles });
  const saveProfile = useMutation({
    mutationFn: () => api.saveSyncProfile(profileName, spec),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["syncProfiles"] }),
  });
  const deleteProfile = useMutation({
    mutationFn: (id: number) => api.deleteSyncProfile(id),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["syncProfiles"] }),
  });

  const withJob = async <T,>(run: (id: string) => Promise<T>) => {
    const id = crypto.randomUUID();
    setJobId(id);
    try {
      return await run(id);
    } finally {
      setJobId(null);
    }
  };
  const preview = useMutation({
    mutationFn: async (s: SyncSpec) => ({
      key: JSON.stringify(s),
      diffs: await withJob((id) => api.syncPreview(id, s)),
    }),
    onSuccess: () => {
      setOverwrite({});
      apply.reset();
    },
  });
  const apply = useMutation({
    mutationFn: async (diffs: TargetDiff[]) => {
      const deleted = diffs.flatMap((d) =>
        d.changes.filter((c) => c.status === "deleted").map((c) => c.path),
      );
      if (deleted.length > 0) {
        const list = deleted.slice(0, 15).join("\n") + (deleted.length > 15 ? "\n…" : "");
        const ok = await ask(t("sync.confirmDelete", { n: deleted.length, files: list }), {
          kind: "warning",
        });
        if (!ok) return null;
      }
      const chosen = Object.fromEntries(Object.entries(overwrite).map(([k, v]) => [k, [...v]]));
      return withJob((id) => api.syncApply(id, spec, chosen));
    },
    onSuccess: (res) => {
      if (!res) return;
      for (const r of res) {
        void qc.invalidateQueries({ queryKey: ["content", r.targetId] });
        void qc.invalidateQueries({ queryKey: ["snapshots", r.targetId] });
      }
    },
  });

  const load = (s: SyncSpec) => {
    setSourceId(s.sourceId);
    setTargets(s.targetIds);
    setPaths(s.paths.filter((p) => PATHS.includes(p)));
    setCustom(s.paths.filter((p) => !PATHS.includes(p)).join("\n"));
    setInclude(s.include.join("\n"));
    setExclude(s.exclude.join("\n"));
    setMode(s.mode);
    setConflict(s.conflict);
  };

  const fresh = preview.data?.key === specKey ? preview.data.diffs : null;
  const total = fresh
    ? fresh.reduce(
        (n, d) =>
          n + d.changes.filter((c) => applies(c, conflict, overwrite[d.targetId] ?? new Set())).length,
        0,
      )
    : 0;
  const nameOf = (id: number) => {
    const i = instances.find((x) => x.id === id);
    return i?.name ?? `#${id}`;
  };
  const toggle = <T,>(list: T[], v: T, on: boolean) => (on ? [...list, v] : list.filter((x) => x !== v));

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto max-w-4xl space-y-6 px-6 py-6">
        <div className="flex flex-wrap items-end gap-2">
          <label className="text-xs text-muted">
            {t("sync.profile")}
            <select
              className={`${inputClass} mt-1 w-56`}
              value=""
              onChange={(e) => {
                const p = profiles.data?.find((x) => x.id === Number(e.target.value));
                if (p) {
                  load(p.spec);
                  setProfileName(p.name);
                  preview.mutate(p.spec);
                }
              }}
            >
              <option value="">{t("sync.profile.pick", { n: profiles.data?.length ?? 0 })}</option>
              {profiles.data?.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
          <label className="text-xs text-muted">
            {t("sync.profile.name")}
            <input
              value={profileName}
              onChange={(e) => setProfileName(e.target.value)}
              className={`${inputClass} mt-1 w-48`}
            />
          </label>
          <Button onClick={() => saveProfile.mutate()} disabled={!profileName.trim()}>
            {t("sync.profile.save")}
          </Button>
          {profiles.data?.some((p) => p.name === profileName.trim()) && (
            <Button
              variant="danger"
              onClick={() => {
                const p = profiles.data.find((x) => x.name === profileName.trim());
                if (p) deleteProfile.mutate(p.id);
              }}
            >
              {t("sync.profile.delete")}
            </Button>
          )}
        </div>
        {(saveProfile.error ?? deleteProfile.error) && (
          <ErrorText>{String(saveProfile.error ?? deleteProfile.error)}</ErrorText>
        )}

        <div className="grid gap-6 md:grid-cols-2">
          <fieldset className="space-y-2">
            <legend className="mb-2 text-sm font-semibold">{t("sync.from")}</legend>
            <select
              aria-label={t("sync.from")}
              className={inputClass}
              value={sourceId}
              onChange={(e) => setSourceId(Number(e.target.value))}
            >
              {instances.map((i) => (
                <option key={i.id} value={i.id}>
                  {i.name}
                </option>
              ))}
            </select>
            <p className="pt-2 text-sm font-semibold">{t("sync.to")}</p>
            <div className="max-h-48 space-y-1 overflow-y-auto">
              {instances
                .filter((i) => i.id !== sourceId)
                .map((i) => (
                  <label key={i.id} className="flex items-center gap-2 text-sm">
                    <input
                      type="checkbox"
                      className="size-4 accent-accent"
                      disabled={i.missing}
                      checked={targets.includes(i.id)}
                      onChange={(e) => setTargets(toggle(targets, i.id, e.target.checked))}
                    />
                    {i.name}
                    <span className="text-xs text-muted">
                      {[i.mcVersion, i.loader].filter(Boolean).join(" · ")}
                    </span>
                  </label>
                ))}
            </div>
          </fieldset>

          <fieldset className="space-y-2">
            <legend className="mb-2 text-sm font-semibold">{t("sync.what")}</legend>
            <div className="grid grid-cols-2 gap-1">
              {PATHS.map((p) => (
                <label key={p} className="flex items-center gap-2 font-mono text-xs">
                  <input
                    type="checkbox"
                    className="size-4 accent-accent"
                    checked={paths.includes(p)}
                    onChange={(e) => setPaths(toggle(paths, p, e.target.checked))}
                  />
                  {p}
                </label>
              ))}
            </div>
            {paths.includes("saves") && <p className="text-xs text-danger">{t("sync.savesWarning")}</p>}
            <label className="block text-xs text-muted">
              {t("sync.custom")}
              <textarea
                rows={2}
                value={custom}
                onChange={(e) => setCustom(e.target.value)}
                placeholder="e.g. config/sodium-options.json"
                className={`${inputClass} mt-1 font-mono`}
              />
            </label>
            <div className="grid grid-cols-2 gap-2">
              <label className="text-xs text-muted">
                {t("sync.include")}
                <textarea
                  rows={2}
                  value={include}
                  onChange={(e) => setInclude(e.target.value)}
                  placeholder="e.g. *.json"
                  className={`${inputClass} mt-1 font-mono`}
                />
              </label>
              <label className="text-xs text-muted">
                {t("sync.exclude")}
                <textarea
                  rows={2}
                  value={exclude}
                  onChange={(e) => setExclude(e.target.value)}
                  placeholder="e.g. *.log"
                  className={`${inputClass} mt-1 font-mono`}
                />
              </label>
            </div>
          </fieldset>
        </div>

        <fieldset>
          <legend className="mb-2 text-sm font-semibold">{t("sync.how")}</legend>
          <div className="grid gap-2 md:grid-cols-3">
            {MODES.map((m) => (
              <label
                key={m}
                className={`cursor-pointer rounded-lg border p-3 ${mode === m ? "border-accent bg-accent/10" : "border-line"}`}
              >
                <span className="flex items-center gap-2 text-sm font-medium">
                  <input
                    type="radio"
                    name="sync-mode"
                    className="accent-accent"
                    checked={mode === m}
                    onChange={() => setMode(m)}
                  />
                  {t(`sync.mode.${m}`)}
                </span>
                <span className="mt-1 block text-xs text-muted">{t(`sync.mode.${m}.hint`)}</span>
              </label>
            ))}
          </div>
          <label className="mt-3 flex items-center gap-2 text-sm">
            {t("sync.conflict")}
            <select
              value={conflict}
              onChange={(e) => setConflict(e.target.value as ConflictPolicy)}
              className="rounded-md border border-line bg-bg px-2 py-1 text-sm"
            >
              {POLICIES.map((p) => (
                <option key={p} value={p}>
                  {t(`sync.conflict.${p}`)}
                </option>
              ))}
            </select>
          </label>
        </fieldset>

        <div className="flex items-center gap-3">
          <Button
            variant="primary"
            onClick={() => preview.mutate(spec)}
            disabled={preview.isPending || apply.isPending || spec.targetIds.length === 0}
          >
            {t("sync.preview")}
          </Button>
          <span className="text-xs text-muted">{t("sync.preview.hint")}</span>
        </div>
        {jobId && (
          <Progress
            done={progress?.done ?? 0}
            total={progress?.total ?? 0}
            label={progress?.label ?? ""}
            onCancel={() => void api.cancelJob(jobId)}
          />
        )}
        {(preview.error ?? apply.error) && <ErrorText>{String(preview.error ?? apply.error)}</ErrorText>}
        {preview.data && !fresh && <p className="text-xs text-muted">{t("sync.stale")}</p>}

        {apply.data && (
          <Results
            results={apply.data}
            nameOf={nameOf}
            onUndo={(id) => {
              selectInstance(id);
              setView("history");
            }}
          />
        )}

        {fresh && !apply.data && (
          <section aria-label={t("sync.diff")} className="space-y-4">
            {fresh.map((d) => (
              <DiffView
                key={d.targetId}
                diff={d}
                name={nameOf(d.targetId)}
                ask={conflict === "ask"}
                chosen={overwrite[d.targetId] ?? new Set()}
                onChoose={(path, on) =>
                  setOverwrite((o) => {
                    const next = new Set(o[d.targetId]);
                    if (on) next.add(path);
                    else next.delete(path);
                    return { ...o, [d.targetId]: next };
                  })
                }
              />
            ))}
            <Button
              variant="primary"
              disabled={total === 0 || apply.isPending}
              onClick={() => apply.mutate(fresh)}
            >
              {t("sync.apply", { n: total })}
            </Button>
          </section>
        )}
      </div>
    </div>
  );
}

function DiffView({
  diff,
  name,
  ask,
  chosen,
  onChoose,
}: {
  diff: TargetDiff;
  name: string;
  ask: boolean;
  chosen: Set<string>;
  onChoose: (path: string, on: boolean) => void;
}) {
  const by = (s: SyncStatus) => diff.changes.filter((c) => c.status === s);
  return (
    <div className="rounded-lg border border-line p-3">
      <h3 className="text-sm font-semibold">{t("sync.into", { name })}</h3>
      <p className="mt-1 text-xs text-muted">
        {ORDER.map((s) => t(`sync.status.${s}` as MessageKey, { n: by(s).length })).join(" · ")}
      </p>
      {ORDER.filter((s) => by(s).length > 0).map((s) => (
        <details key={s} open={s !== "unchanged"} className="mt-2">
          <summary className="cursor-pointer text-xs font-medium">
            {t(`sync.status.${s}` as MessageKey, { n: by(s).length })}
          </summary>
          <ul className="mt-1 max-h-64 space-y-0.5 overflow-y-auto pl-4">
            {by(s).map((c) => (
              <li key={c.path} className="flex items-center gap-2 text-xs">
                {s === "conflict" && ask && (
                  <input
                    type="checkbox"
                    aria-label={t("sync.overwrite", { path: c.path })}
                    className="accent-accent"
                    checked={chosen.has(c.path)}
                    onChange={(e) => onChoose(c.path, e.target.checked)}
                  />
                )}
                <span className="truncate font-mono">{c.path}</span>
                {c.title && <span className="text-muted">{c.title}</span>}
                {c.version && <span className="text-accent">{c.version}</span>}
                {c.note && <span className="text-muted">{c.note}</span>}
                {s === "conflict" && c.targetMtime && (
                  <span className="text-muted">
                    {t("sync.targetNewer", { date: new Date(c.targetMtime * 1000).toLocaleString() })}
                  </span>
                )}
              </li>
            ))}
          </ul>
        </details>
      ))}
    </div>
  );
}

function Results({
  results,
  nameOf,
  onUndo,
}: {
  results: TargetResult[];
  nameOf: (id: number) => string;
  onUndo: (id: number) => void;
}) {
  return (
    <section role="status" className="space-y-2 rounded-lg bg-raised p-3 text-sm">
      {results.map((r) => (
        <div key={r.targetId}>
          <span>{t("sync.done", { name: nameOf(r.targetId), n: r.done })}</span>
          {r.snapshotId !== null && (
            <button
              type="button"
              className="ml-2 text-accent hover:underline"
              onClick={() => onUndo(r.targetId)}
            >
              {t("updates.undoHint")}
            </button>
          )}
          {r.failed.map((f) => (
            <p key={f.fileName} className="text-xs text-danger">
              {f.fileName}: {f.error}
            </p>
          ))}
        </div>
      ))}
    </section>
  );
}
