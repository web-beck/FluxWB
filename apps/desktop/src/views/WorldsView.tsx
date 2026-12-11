import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { ask } from "../components/ConfirmDialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Archive, Copy, FolderOpen, Hash, Package, Play, Trash2, Upload } from "lucide-react";
import { api, type BackupSchedule, type Instance, type World } from "../lib/api";
import { formatBytes, t } from "../lib/i18n";
import { ago } from "../lib/time";
import { useJob } from "../hooks/useContent";
import { useGame } from "../hooks/useGame";
import { useSaveSettings, useSettings } from "../hooks/useSettings";
import { useUi } from "../store";
import { Button, ErrorText, IconButton, InstanceIcon, Progress, Switch, inputClass } from "../components/ui";

const SCHEDULES: BackupSchedule[] = ["off", "exit", "daily"];

export function WorldsView({ instance }: { instance: Instance }) {
  const qc = useQueryClient();
  const key = ["worlds", instance.id];
  const worlds = useQuery({ queryKey: key, queryFn: () => api.listWorlds(instance.id) });
  const running = useGame((s) => s.running.has(instance.id));
  const setView = useUi((s) => s.setView);
  const { jobId, progress, run } = useJob();
  const [panel, setPanel] = useState<{ folder: string; kind: "backups" | "datapacks" } | null>(null);
  const refresh = () => void qc.invalidateQueries({ queryKey: key });

  const action = useMutation({
    mutationFn: (f: () => Promise<unknown>) => f(),
    onSettled: refresh,
  });
  const play = useMutation({
    mutationFn: (w: World) =>
      run((id) => api.launchInstance(instance.id, id, { type: "world", folder: w.folder })),
    onSuccess: () => setView("console"),
  });

  const importWorld = () =>
    action.mutate(async () => {
      const path = await open({ filters: [{ name: t("worlds.zip"), extensions: ["zip"] }] });
      if (typeof path === "string") await run((id) => api.importWorld(instance.id, path, id));
    });
  const exportWorld = (w: World) =>
    action.mutate(async () => {
      const path = await save({
        defaultPath: `${w.name}.zip`,
        filters: [{ name: t("worlds.zip"), extensions: ["zip"] }],
      });
      if (path) await run((id) => api.exportWorld(instance.id, w.folder, path, id));
    });
  const remove = (w: World) =>
    action.mutate(async () => {
      if (await ask(t("worlds.delete.confirm", { name: w.name }), { kind: "warning" }))
        await api.deleteWorld(instance.id, w.folder);
    });

  const error = worlds.error ?? action.error ?? play.error;
  const errorText = error && !String(error).includes("Cancelled") ? String(error) : null;

  return (
    <div className="mx-auto max-w-4xl space-y-4 px-6 py-5">
      <div className="flex flex-wrap items-center gap-3">
        <p className="mr-auto text-xs text-muted">{t("worlds.hint")}</p>
        <BackupSettingsControl />
        <Button onClick={importWorld} disabled={!!jobId}>
          <Upload className="mr-1.5 inline size-3.5" aria-hidden />
          {t("worlds.import")}
        </Button>
      </div>
      {jobId && (
        <Progress
          done={progress?.done ?? 0}
          total={progress?.total ?? 0}
          label={progress?.label ?? ""}
          onCancel={() => void api.cancelJob(jobId)}
        />
      )}
      {errorText && <ErrorText>{errorText}</ErrorText>}
      {worlds.data?.length === 0 && (
        <p className="py-6 text-center text-sm text-muted">{t("worlds.empty")}</p>
      )}
      {worlds.data?.map((w) => {
        const open = panel?.folder === w.folder ? panel.kind : null;
        const toggle = (kind: "backups" | "datapacks") =>
          setPanel(open === kind ? null : { folder: w.folder, kind });
        return (
          <section key={w.folder} className="rounded-lg border border-line bg-surface">
            <div className="flex items-center gap-3 px-4 py-3">
              <InstanceIcon name={w.name} url={w.icon} size="size-12" />
              <div className="min-w-0 flex-1">
                <h3 className="flex items-center gap-2 truncate text-sm font-medium">
                  {w.name}
                  {w.hardcore && (
                    <span className="rounded bg-raised px-1.5 text-[11px] text-danger">
                      {t("worlds.hardcore")}
                    </span>
                  )}
                </h3>
                <p className="truncate text-xs text-muted">
                  {[
                    w.gameMode && t(`worlds.mode.${w.gameMode}`),
                    w.version,
                    w.lastPlayed && t("worlds.played", { when: ago(w.lastPlayed / 1000) }),
                    formatBytes(w.size),
                    w.folder !== w.name && w.folder,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
              </div>
              <Button variant="primary" disabled={running || !!jobId} onClick={() => play.mutate(w)}>
                <Play className="mr-1.5 inline size-3.5" aria-hidden />
                {t("worlds.play")}
              </Button>
              <Button onClick={() => toggle("backups")} aria-expanded={open === "backups"}>
                <Archive className="mr-1.5 inline size-3.5" aria-hidden />
                {t("worlds.backups", { n: w.backups })}
              </Button>
              <Button onClick={() => toggle("datapacks")} aria-expanded={open === "datapacks"}>
                <Package className="mr-1.5 inline size-3.5" aria-hidden />
                {t("worlds.datapacks")}
              </Button>
              <div className="flex">
                {w.seed && (
                  <IconButton
                    label={t("worlds.copySeed")}
                    onClick={() => void navigator.clipboard.writeText(w.seed ?? "")}
                  >
                    <Hash />
                  </IconButton>
                )}
                <IconButton label={t("worlds.export")} disabled={!!jobId} onClick={() => exportWorld(w)}>
                  <Upload className="rotate-180" />
                </IconButton>
                <IconButton
                  label={t("worlds.duplicate")}
                  onClick={() => action.mutate(() => api.duplicateWorld(instance.id, w.folder))}
                >
                  <Copy />
                </IconButton>
                <IconButton
                  label={t("worlds.openFolder")}
                  onClick={() => void revealItemInDir(`${instance.path}/saves/${w.folder}/level.dat`)}
                >
                  <FolderOpen />
                </IconButton>
                <IconButton
                  label={t("worlds.delete")}
                  className="hover:text-danger"
                  onClick={() => remove(w)}
                >
                  <Trash2 />
                </IconButton>
              </div>
            </div>
            {open === "backups" && <Backups instance={instance} world={w} onChange={refresh} />}
            {open === "datapacks" && <Datapacks instance={instance} world={w} />}
          </section>
        );
      })}
    </div>
  );
}

function BackupSettingsControl() {
  const settings = useSettings();
  const saveSettings = useSaveSettings();
  const s = settings.data;
  if (!s) return null;
  const set = (worldBackups: Partial<typeof s.worldBackups>) =>
    saveSettings.mutate({ ...s, worldBackups: { ...s.worldBackups, ...worldBackups } });
  return (
    <div className="flex items-center gap-2 text-xs whitespace-nowrap text-muted">
      <label htmlFor="backup-schedule">{t("worlds.schedule")}</label>
      <select
        id="backup-schedule"
        className={`${inputClass} w-auto py-1 text-xs`}
        value={s.worldBackups.schedule}
        onChange={(e) => set({ schedule: e.target.value as BackupSchedule })}
      >
        {SCHEDULES.map((v) => (
          <option key={v} value={v}>
            {t(`worlds.schedule.${v}`)}
          </option>
        ))}
      </select>
      {s.worldBackups.schedule !== "off" && (
        <>
          <label htmlFor="backup-keep">{t("worlds.keep")}</label>
          <input
            id="backup-keep"
            type="number"
            min={1}
            max={100}
            className={`${inputClass} w-16 py-1 text-xs`}
            value={s.worldBackups.keep}
            onChange={(e) => {
              const keep = Math.round(Number(e.target.value));
              if (keep >= 1 && keep <= 100) set({ keep });
            }}
          />
        </>
      )}
    </div>
  );
}

function Backups({ instance, world, onChange }: { instance: Instance; world: World; onChange: () => void }) {
  const qc = useQueryClient();
  const key = ["backups", instance.id, world.folder];
  const list = useQuery({ queryKey: key, queryFn: () => api.listBackups(instance.id, world.folder) });
  const { jobId, progress, run } = useJob();
  const act = useMutation({
    mutationFn: (f: () => Promise<unknown>) => f(),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: key });
      onChange();
    },
  });
  const error = list.error ?? act.error;

  return (
    <div className="space-y-2 border-t border-line px-4 py-3">
      <div className="flex items-center gap-3">
        <p className="mr-auto text-xs text-muted">{t("worlds.backups.hint")}</p>
        <Button
          className="shrink-0"
          disabled={!!jobId}
          onClick={() => act.mutate(() => run((id) => api.backupWorld(instance.id, world.folder, id)))}
        >
          {t("worlds.backupNow")}
        </Button>
      </div>
      {jobId && (
        <Progress done={progress?.done ?? 0} total={progress?.total ?? 0} label={progress?.label ?? ""} />
      )}
      {error && !String(error).includes("Cancelled") && <ErrorText>{String(error)}</ErrorText>}
      {list.data?.length === 0 && <p className="text-xs text-muted">{t("worlds.backups.empty")}</p>}
      <ul>
        {list.data?.map((b) => (
          <li
            key={b.file}
            className="flex items-center gap-3 border-b border-line py-1.5 text-sm last:border-b-0"
          >
            <span className="mr-auto">
              {new Date(b.createdAt).toLocaleString()}
              <span className="ml-2 text-xs text-muted">
                {b.auto ? t("worlds.backup.auto") : t("worlds.backup.manual")} · {formatBytes(b.size)}
              </span>
            </span>
            <Button
              disabled={!!jobId}
              onClick={() =>
                act.mutate(async () => {
                  const when = new Date(b.createdAt).toLocaleString();
                  if (await ask(t("worlds.restore.confirm", { name: world.name, when }), { kind: "warning" }))
                    await run((id) => api.restoreBackup(instance.id, world.folder, b.file, id));
                })
              }
            >
              {t("worlds.restore")}
            </Button>
            <IconButton
              label={t("worlds.backup.delete")}
              className="hover:text-danger"
              onClick={() =>
                act.mutate(async () => {
                  if (await ask(t("worlds.backup.delete.confirm"), { kind: "warning" }))
                    await api.deleteBackup(instance.id, world.folder, b.file);
                })
              }
            >
              <Trash2 />
            </IconButton>
          </li>
        ))}
      </ul>
    </div>
  );
}

function Datapacks({ instance, world }: { instance: Instance; world: World }) {
  const qc = useQueryClient();
  const key = ["datapacks", instance.id, world.folder];
  const list = useQuery({ queryKey: key, queryFn: () => api.listDatapacks(instance.id, world.folder) });
  const [query, setQuery] = useState("");
  const [searched, setSearched] = useState<string | null>(null);
  const results = useQuery({
    queryKey: ["datapackSearch", searched, instance.mcVersion],
    queryFn: () => api.searchDatapacks(searched ?? "", instance.mcVersion),
    enabled: searched !== null,
  });
  const { jobId, run } = useJob();
  const act = useMutation({
    mutationFn: (f: () => Promise<unknown>) => f(),
    onSettled: () => void qc.invalidateQueries({ queryKey: key }),
  });
  const error = list.error ?? act.error ?? results.error;

  return (
    <div className="space-y-3 border-t border-line px-4 py-3">
      {error && <ErrorText>{String(error)}</ErrorText>}
      {list.data?.length === 0 && <p className="text-xs text-muted">{t("worlds.datapacks.empty")}</p>}
      <ul>
        {list.data?.map((d) => (
          <li key={d.file} className="flex items-center gap-3 border-b border-line py-1.5 last:border-b-0">
            <InstanceIcon name={d.file} url={d.icon} size="size-7" />
            <div className={`min-w-0 flex-1 ${d.enabled ? "" : "opacity-55"}`}>
              <div className="truncate text-sm">{d.file}</div>
              {d.description && <div className="truncate text-xs text-muted">{d.description}</div>}
            </div>
            <Switch
              checked={d.enabled}
              label={t("worlds.datapack.toggle", { name: d.file })}
              onChange={() =>
                act.mutate(() => api.setDatapackEnabled(instance.id, world.folder, d.file, !d.enabled))
              }
            />
            <IconButton
              label={t("worlds.datapack.remove")}
              className="hover:text-danger"
              onClick={() => act.mutate(() => api.removeDatapack(instance.id, world.folder, d.file))}
            >
              <Trash2 />
            </IconButton>
          </li>
        ))}
      </ul>
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          setSearched(query);
        }}
      >
        <input
          className={inputClass}
          placeholder={t("worlds.datapacks.search")}
          aria-label={t("worlds.datapacks.search")}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <Button type="submit" className="shrink-0">
          {t("worlds.datapacks.find")}
        </Button>
        <Button
          className="shrink-0"
          onClick={() =>
            act.mutate(async () => {
              const paths = await open({
                multiple: true,
                filters: [{ name: t("worlds.zip"), extensions: ["zip"] }],
              });
              if (paths?.length) await api.addDatapacks(instance.id, world.folder, paths);
            })
          }
        >
          {t("worlds.datapacks.addFile")}
        </Button>
      </form>
      {results.data && (
        <ul className="max-h-72 overflow-y-auto">
          {results.data.length === 0 && <li className="text-xs text-muted">{t("worlds.datapacks.none")}</li>}
          {results.data.map((h) => (
            <li key={h.id} className="flex items-center gap-3 py-1.5">
              <InstanceIcon name={h.title} url={h.iconUrl} size="size-7" />
              <div className="min-w-0 flex-1">
                <div className="truncate text-sm">
                  {h.title} <span className="text-xs text-muted">{h.author}</span>
                </div>
                <div className="truncate text-xs text-muted">{h.description}</div>
              </div>
              <Button
                disabled={!!jobId}
                onClick={() =>
                  act.mutate(() => run((id) => api.installDatapack(instance.id, world.folder, h.id, id)))
                }
              >
                {t("worlds.datapacks.install")}
              </Button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
