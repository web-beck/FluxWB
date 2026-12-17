import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { api, type Hit, type InstallRoot, type Instance, type Loader } from "../lib/api";
import { compact, t, type MessageKey } from "../lib/i18n";
import { useInstances } from "../hooks/useInstances";
import { useJobProgress } from "../hooks/useContent";
import { useUi } from "../store";
import { Modal } from "./Modal";
import { Button, ErrorText, InstanceIcon, Progress, inputClass } from "./ui";

type Tab = "custom" | "preset" | "modpack" | "share" | "import";
const TABS: Tab[] = ["custom", "preset", "modpack", "share", "import"];
const LOADERS: Loader[] = ["vanilla", "fabric", "quilt", "neoforge", "forge"];

/** Built-in starters: Modrinth projects, resolved for the chosen version and loader. */
const STARTERS: { id: string; label: MessageKey; slugs: string[] }[] = [
  { id: "performance", label: "create.starter.performance", slugs: ["sodium", "lithium", "ferrite-core"] },
  { id: "shaders", label: "create.starter.shaders", slugs: ["sodium", "iris"] },
  { id: "qol", label: "create.starter.qol", slugs: ["modmenu", "appleskin", "jade"] },
];

const selectClass = "w-full rounded-md border border-line bg-bg px-2 py-1.5 text-sm";

/** The "+" dialog: a new FluxWB instance from scratch, a preset, a modpack, or a copy. */
export function CreateInstanceDialog() {
  const dialog = useUi((s) => s.dialog);
  const open = dialog === "create" || dialog === "createFirst";
  return (
    <Modal open={open} onClose={() => useUi.getState().openDialog(null)} title={t("create.title")}>
      {open && <Create first={dialog === "createFirst"} />}
    </Modal>
  );
}

function Create({ first }: { first: boolean }) {
  const qc = useQueryClient();
  const { selectInstance, setView, openDialog } = useUi();
  const [tab, setTab] = useState<Tab>(first ? "preset" : "custom");
  const versions = useQuery({
    queryKey: ["gameVersions"],
    queryFn: api.listGameVersions,
    staleTime: Infinity,
  });
  const [name, setName] = useState("");
  const [mc, setMc] = useState<string | null>(null);
  const [loader, setLoader] = useState<Loader>(first ? "fabric" : "vanilla");
  const presets = useQuery({ queryKey: ["presets"], queryFn: api.listPresets });
  const [preset, setPreset] = useState("starter:performance");
  const [file, setFile] = useState<string | null>(null);
  const [pack, setPack] = useState<Hit | null>(null);
  const [query, setQuery] = useState("");
  const [searched, setSearched] = useState("");
  const packs = useQuery({
    queryKey: ["modpackSearch", searched],
    queryFn: () => api.searchModpacks(searched),
    enabled: tab === "modpack",
    staleTime: 5 * 60_000,
  });
  const instances = useInstances().data ?? [];
  const [jobId, setJobId] = useState<string | null>(null);
  const progress = useJobProgress(jobId);
  const [step, setStep] = useState<string | null>(null);
  const [done, setDone] = useState<{ instance: Instance; notes: string[] } | null>(null);

  const version = mc ?? versions.data?.[0] ?? "";
  const withJob = async <T,>(label: string, f: (id: string) => Promise<T>) => {
    const id = crypto.randomUUID();
    setStep(label);
    setJobId(id);
    try {
      return await f(id);
    } finally {
      setJobId(null);
    }
  };

  const rootsFor = async (key: string): Promise<InstallRoot[]> => {
    if (key.startsWith("starter:")) {
      const s = STARTERS.find((x) => `starter:${x.id}` === key);
      // The install plan matches Modrinth projects by id, so look the slugs up first.
      const hits = await api.getProjects("modrinth", s?.slugs ?? []);
      return hits.map((h) => ({ source: "modrinth", projectId: h.id, versionId: null }));
    }
    const p = presets.data?.find((x) => String(x.id) === key);
    return (p?.items ?? []).map((i) => ({ source: i.source, projectId: i.projectId, versionId: null }));
  };

  const run = useMutation({
    mutationFn: async (): Promise<{ instance: Instance; notes: string[] }> => {
      const notes: string[] = [];
      let instance: Instance;
      if (tab === "modpack") {
        const res = await withJob(t("create.step.modpack"), (id) => {
          if (pack) return api.installModpack(id, pack.id);
          if (file) return api.importMrpack(id, file, null, null);
          throw new Error(t("create.modpack.none"));
        });
        await qc.invalidateQueries({ queryKey: ["instances"] });
        const list = await api.listInstances();
        instance = list.find((i) => i.id === res.instanceId) as Instance;
        notes.push(...res.failed.map((f) => `${f.fileName}: ${f.error}`));
      } else {
        setStep(t("create.step.create"));
        instance = await api.createInstance(name || defaultName(version, loader), version, loader, null);
      }
      await qc.invalidateQueries({ queryKey: ["instances"] });
      await withJob(t("create.step.files"), (id) => api.prepareInstance(instance.id, id));
      if (tab === "preset") {
        const roots = await rootsFor(preset);
        const plan = await withJob(t("create.step.resolve"), (id) => api.installPlan(instance.id, id, roots));
        const picks = plan.installs
          .filter((i) => !i.manualUrl)
          .map((i) => ({ source: i.source, projectId: i.projectId, versionId: i.versionId }));
        if (picks.length > 0) {
          const res = await withJob(t("create.step.mods"), (id) =>
            api.installVersions(instance.id, id, picks),
          );
          notes.push(...res.failed.map((f) => `${f.fileName}: ${f.error}`));
        }
        notes.push(...plan.warnings);
      }
      return { instance, notes };
    },
    onSuccess: (r) => {
      setDone(r);
      selectInstance(r.instance.id);
      void qc.invalidateQueries({ queryKey: ["content", r.instance.id] });
    },
    onSettled: () => setStep(null),
  });

  const convert = useMutation({
    mutationFn: (id: number) => withJob(t("create.step.copy"), (job) => api.convertInstance(id, job)),
    onSuccess: (instance) => {
      setDone({ instance, notes: [] });
      selectInstance(instance.id);
      void qc.invalidateQueries({ queryKey: ["instances"] });
    },
    onSettled: () => setStep(null),
  });

  const busy = run.isPending || convert.isPending;
  const error = [run.error, convert.error].find((e) => e && !String(e).includes("Cancelled"));

  if (done) {
    return (
      <div className="space-y-3 text-sm">
        <p>{t("create.done", { name: done.instance.name })}</p>
        {done.notes.length > 0 && (
          <ul className="max-h-40 list-disc space-y-1 overflow-y-auto pl-5 text-xs text-muted">
            {done.notes.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
        )}
        <div className="flex justify-end gap-2">
          <Button
            onClick={() => {
              openDialog(null);
              setView("library");
            }}
          >
            {t("create.open")}
          </Button>
          <Button
            variant="primary"
            onClick={() => {
              openDialog(null);
              setView("console");
              void api.launchInstance(done.instance.id, crypto.randomUUID());
            }}
          >
            {t("create.play")}
          </Button>
        </div>
      </div>
    );
  }

  if (busy) {
    return (
      <div className="space-y-3 text-sm">
        <p>{step}</p>
        <Progress
          done={progress?.done ?? 0}
          total={progress?.total ?? 0}
          label={progress?.label ?? ""}
          onCancel={jobId ? () => void api.cancelJob(jobId) : undefined}
        />
        <p className="text-xs text-muted">{t("create.cancelNote")}</p>
      </div>
    );
  }

  const fields = (
    <div className="grid grid-cols-2 gap-3">
      <label className="col-span-2 text-xs text-muted">
        {t("create.name")}
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder={defaultName(version, loader)}
          className={`${inputClass} mt-1`}
        />
      </label>
      <label className="text-xs text-muted">
        {t("create.version")}
        <select value={version} onChange={(e) => setMc(e.target.value)} className={`${selectClass} mt-1`}>
          {versions.data?.map((v) => (
            <option key={v} value={v}>
              {v}
            </option>
          ))}
        </select>
      </label>
      <label className="text-xs text-muted">
        {t("create.loader")}
        <select
          value={loader}
          onChange={(e) => setLoader(e.target.value as Loader)}
          className={`${selectClass} mt-1`}
        >
          {LOADERS.map((l) => (
            <option key={l} value={l}>
              {t(`loader.${l}`)}
            </option>
          ))}
        </select>
      </label>
    </div>
  );

  return (
    <div className="space-y-4 text-sm">
      <div role="tablist" className="flex flex-wrap gap-1">
        {TABS.map((x) => (
          <button
            key={x}
            type="button"
            role="tab"
            aria-selected={tab === x}
            onClick={() => setTab(x)}
            className={`rounded-md px-3 py-1.5 ${tab === x ? "bg-raised font-medium" : "text-muted hover:text-fg"}`}
          >
            {t(`create.tab.${x}`)}
          </button>
        ))}
      </div>

      {tab === "custom" && fields}

      {tab === "preset" && (
        <>
          {fields}
          <label className="block text-xs text-muted">
            {t("create.preset")}
            <select
              value={preset}
              onChange={(e) => setPreset(e.target.value)}
              className={`${selectClass} mt-1`}
            >
              {STARTERS.map((s) => (
                <option key={s.id} value={`starter:${s.id}`}>
                  {t(s.label)}
                </option>
              ))}
              {presets.data?.map((p) => (
                <option key={p.id} value={String(p.id)}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
          <p className="text-xs text-muted">{t("create.preset.hint")}</p>
        </>
      )}

      {tab === "modpack" && (
        <div className="space-y-2">
          <div className="flex items-center gap-2">
            <Button
              onClick={() =>
                void pickFile({
                  filters: [{ name: t("import.modpacks"), extensions: ["mrpack", "zip"] }],
                }).then((f) => {
                  if (typeof f !== "string") return;
                  setFile(f);
                  setPack(null);
                })
              }
            >
              {t("import.choose")}
            </Button>
            <span className="truncate text-xs text-muted">{file ?? t("import.none")}</span>
          </div>
          <p className="text-xs text-muted">{t("create.modpack.hint")}</p>
          <form
            className="flex gap-2 pt-2"
            onSubmit={(e) => {
              e.preventDefault();
              setSearched(query.trim());
            }}
          >
            <input
              className={inputClass}
              placeholder={t("create.modpack.search")}
              aria-label={t("create.modpack.search")}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <Button type="submit" className="shrink-0">
              {t("worlds.datapacks.find")}
            </Button>
          </form>
          {packs.error && <ErrorText>{String(packs.error)}</ErrorText>}
          <ul className="max-h-64 space-y-1 overflow-y-auto">
            {packs.data?.length === 0 && (
              <li className="text-xs text-muted">{t("create.modpack.noResults")}</li>
            )}
            {packs.data?.map((h) => (
              <li key={h.id}>
                <button
                  type="button"
                  aria-pressed={pack?.id === h.id}
                  onClick={() => {
                    setPack(h);
                    setFile(null);
                  }}
                  className={`flex w-full items-center gap-3 rounded-md px-2 py-1.5 text-left ${
                    pack?.id === h.id ? "bg-raised ring-1 ring-accent" : "hover:bg-raised"
                  }`}
                >
                  <InstanceIcon name={h.title} url={h.iconUrl} size="size-8" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm">
                      {h.title} <span className="text-xs text-muted">{h.author}</span>
                    </span>
                    <span className="block truncate text-xs text-muted">{h.description}</span>
                  </span>
                  <span className="shrink-0 text-xs text-muted">{compact.format(h.downloads)}</span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}

      {tab === "share" && <p className="text-muted">{t("create.share.soon")}</p>}

      {tab === "import" && (
        <div className="space-y-2">
          <p className="text-xs text-muted">{t("create.import.hint")}</p>
          <ul className="max-h-60 space-y-1 overflow-y-auto">
            {instances
              .filter((i) => i.launcher !== "fluxwb" && !i.missing)
              .map((i) => (
                <li key={i.id} className="flex items-center gap-2">
                  <span className="min-w-0 flex-1 truncate">
                    {i.name} <span className="text-xs text-muted">({t(`launcher.${i.launcher}`)})</span>
                  </span>
                  <Button onClick={() => convert.mutate(i.id)}>{t("create.import.copy")}</Button>
                </li>
              ))}
          </ul>
        </div>
      )}

      {error && <ErrorText>{String(error)}</ErrorText>}

      {(tab === "custom" || tab === "preset" || tab === "modpack") && (
        <div className="flex justify-end gap-2">
          <Button onClick={() => openDialog(null)}>{t("action.cancel")}</Button>
          <Button
            variant="primary"
            disabled={(tab !== "modpack" && !version) || (tab === "modpack" && !file && !pack)}
            onClick={() => run.mutate()}
          >
            {t("create.create")}
          </Button>
        </div>
      )}
    </div>
  );
}

function defaultName(version: string, loader: Loader): string {
  return loader === "vanilla" ? `Minecraft ${version}` : `${t(`loader.${loader}`)} ${version}`;
}
