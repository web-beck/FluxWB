import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ChevronDown, ChevronRight, Pin, PinOff, RefreshCw } from "lucide-react";
import {
  api,
  type BatchResult,
  type Channel,
  type Instance,
  type Update,
  type UpdateCheck,
} from "../lib/api";
import { t } from "../lib/i18n";
import { useJobProgress } from "../hooks/useContent";
import { checkAll, updatesQuery, useUpdates } from "../hooks/useUpdates";
import { useInstances } from "../hooks/useInstances";
import { useUi } from "../store";
import { Modal } from "../components/Modal";
import { Markdown } from "../components/Markdown";
import { Button, ErrorText, IconButton, InstanceIcon, Progress, inputClass } from "../components/ui";

const CHANNELS: Channel[] = ["release", "beta", "alpha"];

export function UpdatesView({ instance }: { instance: Instance }) {
  const qc = useQueryClient();
  const instances = useInstances().data ?? [];
  const setView = useUi((s) => s.setView);
  const { query, jobId: checkJob } = useUpdates(instance.id);
  const [applyJob, setApplyJob] = useState<string | null>(null);
  const progress = useJobProgress(applyJob ?? checkJob);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [open, setOpen] = useState<string | null>(null);
  const [result, setResult] = useState<BatchResult | null>(null);
  const [upgrading, setUpgrading] = useState(false);

  const updates = useMemo(() => query.data?.updates ?? [], [query.data]);
  const ready = updates.filter((u) => !u.pinned && !u.blocked);
  const chosen = ready.filter((u) => selected.has(u.fileName));

  const patch = (fn: (u: Update[]) => Update[]) =>
    qc.setQueryData<UpdateCheck>(
      updatesQuery(instance.id).queryKey,
      (old) => old && { ...old, updates: fn(old.updates) },
    );

  const apply = useMutation({
    mutationFn: async (list: Update[]) => {
      const id = crypto.randomUUID();
      setApplyJob(id);
      setResult(null);
      try {
        const reqs = list.map(({ source, kind, fileName, versionId, title, currentVersion }) => ({
          source,
          kind,
          fileName,
          versionId,
          title,
          currentVersion,
        }));
        return { list, res: await api.applyUpdates(instance.id, id, reqs) };
      } finally {
        setApplyJob(null);
      }
    },
    onSuccess: ({ list, res }) => {
      setResult(res);
      const failed = new Set(res.failed.map((f) => f.fileName));
      const done = new Set(list.map((u) => u.fileName).filter((n) => !failed.has(n)));
      patch((all) => all.filter((u) => !done.has(u.fileName)));
      setSelected(new Set());
      void qc.invalidateQueries({ queryKey: ["content", instance.id] });
      void qc.invalidateQueries({ queryKey: ["snapshots", instance.id] });
    },
  });

  const pref = useMutation({
    mutationFn: async ({ u, pinned, channel }: { u: Update; pinned: boolean; channel: Channel | null }) => {
      await api.setContentPref(instance.id, u.projectId, { pinned, channel });
      return { u, pinned, channel };
    },
    onSuccess: ({ u, pinned, channel }) => {
      patch((all) => all.map((x) => (x.projectId === u.projectId ? { ...x, pinned } : x)));
      // A different channel can change which version is offered.
      if (channel !== u.channel) void query.refetch();
    },
  });

  const checking = query.isFetching;
  const busy = checking || apply.isPending;
  const error = query.error ?? apply.error ?? pref.error;

  return (
    <div className="flex h-full flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-6 py-3">
        <Button variant="primary" onClick={() => void query.refetch()} disabled={busy}>
          <RefreshCw className={`mr-1.5 inline size-3.5 ${checking ? "animate-spin" : ""}`} aria-hidden />
          {t("updates.check")}
        </Button>
        <Button onClick={() => void checkAll(qc, instances)} disabled={busy}>
          {t("updates.checkAll")}
        </Button>
        <Button onClick={() => setUpgrading(true)} disabled={busy}>
          {t("updates.upgrade")}
        </Button>
        <span className="ml-auto text-xs text-muted">
          {query.data &&
            t("updates.checkedAt", {
              time: new Date(query.data.checkedAt * 1000).toLocaleString(),
              n: query.data.checked,
            })}
        </span>
        {ready.length > 0 && (
          <Button variant="primary" onClick={() => apply.mutate(ready)} disabled={busy}>
            {t("updates.updateAll", { n: ready.length })}
          </Button>
        )}
      </div>

      {busy && (
        <div className="border-b border-line px-6 py-2">
          <Progress
            done={progress?.done ?? 0}
            total={progress?.total ?? 0}
            label={progress?.label || t(apply.isPending ? "updates.downloading" : "updates.checking")}
            onCancel={progress ? () => void api.cancelJob(progress.jobId) : undefined}
          />
        </div>
      )}
      {error && (
        <div className="px-6 pt-3">
          <ErrorText>{String(error)}</ErrorText>
        </div>
      )}
      {result && (
        <div className="border-b border-line bg-raised px-6 py-2 text-xs">
          <span>{t("updates.done", { n: result.done })} </span>
          {result.snapshotId !== null && (
            <button type="button" className="text-accent hover:underline" onClick={() => setView("history")}>
              {t("updates.undoHint")}
            </button>
          )}
          {result.failed.map((f) => (
            <p key={f.fileName} className="mt-1 text-danger">
              {f.fileName}: {f.error}
            </p>
          ))}
        </div>
      )}

      <div className="flex-1 overflow-y-auto px-4 py-2">
        {!query.data && !checking && (
          <p className="p-6 text-center text-sm text-muted">{t("updates.never")}</p>
        )}
        {query.data && updates.length === 0 && (
          <p className="p-6 text-center text-sm text-muted">{t("updates.none")}</p>
        )}
        {query.data && query.data.skipped > 0 && (
          <p className="px-2 py-2 text-xs text-muted">{t("updates.cfSkipped", { n: query.data.skipped })}</p>
        )}
        <ul>
          {updates.map((u) => (
            <UpdateRow
              key={u.fileName}
              u={u}
              selected={selected.has(u.fileName)}
              open={open === u.fileName}
              busy={busy}
              onSelect={(on) =>
                setSelected((s) => {
                  const next = new Set(s);
                  if (on) next.add(u.fileName);
                  else next.delete(u.fileName);
                  return next;
                })
              }
              onOpen={() => setOpen(open === u.fileName ? null : u.fileName)}
              onUpdate={() => apply.mutate([u])}
              onPin={() => pref.mutate({ u, pinned: !u.pinned, channel: u.channel })}
              onChannel={(channel) => pref.mutate({ u, pinned: u.pinned, channel })}
            />
          ))}
        </ul>
      </div>

      {chosen.length > 0 && (
        <div className="flex items-center gap-2 border-t border-line bg-surface px-6 py-3">
          <span className="mr-auto text-sm">{t("library.selected", { n: chosen.length })}</span>
          <Button variant="primary" onClick={() => apply.mutate(chosen)} disabled={busy}>
            {t("updates.updateSelected")}
          </Button>
          <Button onClick={() => setSelected(new Set())}>{t("action.selectNone")}</Button>
        </div>
      )}

      <Modal open={upgrading} onClose={() => setUpgrading(false)} title={t("upgrade.title")}>
        <UpgradePreview instance={instance} />
      </Modal>
    </div>
  );
}

function UpdateRow({
  u,
  selected,
  open,
  busy,
  onSelect,
  onOpen,
  onUpdate,
  onPin,
  onChannel,
}: {
  u: Update;
  selected: boolean;
  open: boolean;
  busy: boolean;
  onSelect: (on: boolean) => void;
  onOpen: () => void;
  onUpdate: () => void;
  onPin: () => void;
  onChannel: (c: Channel | null) => void;
}) {
  return (
    <li className="border-b border-line py-2">
      <div className={`flex items-center gap-3 px-2 ${u.pinned ? "opacity-60" : ""}`}>
        <input
          type="checkbox"
          aria-label={t("library.select", { name: u.title })}
          className="size-4 accent-accent"
          checked={selected}
          disabled={u.pinned || u.blocked}
          onChange={(e) => onSelect(e.target.checked)}
        />
        <IconButton label={t(open ? "updates.hideChangelog" : "updates.showChangelog")} onClick={onOpen}>
          {open ? <ChevronDown /> : <ChevronRight />}
        </IconButton>
        <InstanceIcon name={u.title} url={u.iconUrl} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="truncate text-sm font-medium">{u.title}</span>
            {u.versionType !== "release" && (
              <span className="shrink-0 rounded bg-raised px-1.5 py-0.5 text-[10px] text-muted">
                {t(`settings.channel.${u.versionType}`)}
              </span>
            )}
            {u.pinned && (
              <span className="shrink-0 rounded bg-raised px-1.5 py-0.5 text-[10px] text-muted">
                {t("updates.held")}
              </span>
            )}
          </div>
          <div className="truncate text-xs text-muted">
            {u.currentVersion || t("updates.unknownVersion")} →{" "}
            <span className="text-fg">{u.versionNumber}</span> ·{" "}
            {new Date(u.datePublished).toLocaleDateString()}
          </div>
        </div>
        <select
          aria-label={t("updates.channel", { name: u.title })}
          value={u.channel ?? ""}
          onChange={(e) => onChannel((e.target.value || null) as Channel | null)}
          className="rounded-md border border-line bg-bg px-2 py-1 text-xs"
        >
          <option value="">{t("updates.channel.default")}</option>
          {CHANNELS.map((c) => (
            <option key={c} value={c}>
              {t(`updates.channel.${c}`)}
            </option>
          ))}
        </select>
        <IconButton label={t(u.pinned ? "updates.unpin" : "updates.pin")} onClick={onPin}>
          {u.pinned ? <PinOff /> : <Pin />}
        </IconButton>
        {u.blocked ? (
          <Button onClick={() => void openUrl(u.url)} title={t("browse.blocked.hint")}>
            {t("browse.blocked", { source: t(`source.${u.source}`) })}
          </Button>
        ) : (
          <Button onClick={onUpdate} disabled={busy || u.pinned}>
            {t("updates.update")}
          </Button>
        )}
      </div>
      {open && (
        <div className="mt-2 ml-20 max-h-64 overflow-y-auto rounded-md bg-surface p-3 text-xs">
          {u.changelog?.trim() ? <Markdown source={u.changelog} /> : t("updates.noChangelog")}
        </div>
      )}
    </li>
  );
}

function UpgradePreview({ instance }: { instance: Instance }) {
  const versions = useQuery({
    queryKey: ["gameVersions"],
    queryFn: api.listGameVersions,
    staleTime: Infinity,
  });
  const [target, setTarget] = useState("");
  const [jobId, setJobId] = useState<string | null>(null);
  const progress = useJobProgress(jobId);
  const run = useMutation({
    mutationFn: async (mc: string) => {
      const id = crypto.randomUUID();
      setJobId(id);
      try {
        return await api.upgradePreview(instance.id, id, mc);
      } finally {
        setJobId(null);
      }
    },
  });
  const rows = (run.data ?? []).filter((r) => r.enabled);
  const groups = [
    { key: "upgrade.compatible", list: rows.filter((r) => r.targetVersion) },
    { key: "upgrade.missing", list: rows.filter((r) => r.identified && !r.targetVersion) },
    { key: "upgrade.unknown", list: rows.filter((r) => !r.identified) },
  ] as const;

  return (
    <div className="space-y-3 text-sm">
      <p className="text-xs text-muted">{t("upgrade.hint", { current: instance.mcVersion ?? "?" })}</p>
      <div className="flex gap-2">
        <select
          aria-label={t("upgrade.target")}
          value={target}
          onChange={(e) => setTarget(e.target.value)}
          className={inputClass}
        >
          <option value="">{t("upgrade.target")}</option>
          {versions.data?.map((v) => (
            <option key={v} value={v}>
              {v}
            </option>
          ))}
        </select>
        <Button variant="primary" disabled={!target || run.isPending} onClick={() => run.mutate(target)}>
          {t("upgrade.run")}
        </Button>
      </div>
      {run.isPending && (
        <Progress done={progress?.done ?? 0} total={progress?.total ?? 0} label={progress?.label ?? ""} />
      )}
      {(versions.error ?? run.error) && <ErrorText>{String(versions.error ?? run.error)}</ErrorText>}
      {run.data && (
        <div className="max-h-[50vh] space-y-3 overflow-y-auto">
          {groups.map(({ key, list }) => (
            <details key={key} open={key !== "upgrade.compatible"}>
              <summary className="cursor-pointer text-xs font-medium">{t(key, { n: list.length })}</summary>
              <ul className="mt-1 space-y-0.5 text-xs">
                {list.map((r) => (
                  <li key={r.fileName} className="flex justify-between gap-3">
                    <span className="truncate">{r.title}</span>
                    <span className="shrink-0 text-muted">
                      {r.targetVersion ? `${r.currentVersion ?? "?"} → ${r.targetVersion}` : r.fileName}
                    </span>
                  </li>
                ))}
              </ul>
            </details>
          ))}
        </div>
      )}
    </div>
  );
}
