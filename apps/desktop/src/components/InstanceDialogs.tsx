import { useEffect, useState, type ChangeEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { ask } from "./ConfirmDialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, LOADERS, type Instance, type InstanceEdit, type Loader } from "../lib/api";
import { t } from "../lib/i18n";
import { describe, useSelectedInstance } from "../hooks/useInstances";
import { useUi } from "../store";
import { Modal } from "./Modal";
import { Button, ErrorText, InstanceIcon, inputClass } from "./ui";

/** All instance dialogs; which one is open lives in the UI store. */
export function InstanceDialogs() {
  const dialog = useUi((s) => s.dialog);
  const close = () => useUi.getState().openDialog(null);
  const selected = useSelectedInstance();
  return (
    <>
      <Modal open={dialog === "add"} onClose={close} title={t("add.title")}>
        <AddForm onDone={close} />
      </Modal>
      <Modal open={dialog === "scan"} onClose={close} title={t("scan.title")}>
        <ScanList onDone={close} />
      </Modal>
      <Modal open={dialog === "edit" && !!selected} onClose={close} title={t("edit.title")}>
        {selected && <EditForm instance={selected} onDone={close} />}
      </Modal>
    </>
  );
}

function useAdded() {
  const qc = useQueryClient();
  return (added: Instance) => {
    useUi.getState().selectInstance(added.id);
    return qc.invalidateQueries({ queryKey: ["instances"] });
  };
}

function AddForm({ onDone }: { onDone: () => void }) {
  const [path, setPath] = useState("");
  const added = useAdded();
  const add = useMutation({
    mutationFn: () => api.addInstance(path),
    onSuccess: async (i) => {
      await added(i);
      onDone();
    },
  });

  const browse = async () => {
    const picked = await openDialog({ directory: true });
    if (typeof picked === "string") setPath(picked);
  };

  return (
    <form
      className="space-y-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (path.trim()) add.mutate();
      }}
    >
      <p className="text-sm text-muted">{t("add.hint")}</p>
      <div className="flex gap-2">
        <input
          autoFocus
          value={path}
          onChange={(e) => setPath(e.target.value)}
          aria-label={t("add.path")}
          placeholder={t("add.path")}
          className={inputClass}
        />
        <Button onClick={browse}>{t("add.browse")}</Button>
      </div>
      {add.error && <ErrorText>{String(add.error)}</ErrorText>}
      <div className="flex justify-end gap-2 pt-2">
        <Button onClick={onDone}>{t("action.cancel")}</Button>
        <Button type="submit" variant="primary" disabled={!path.trim() || add.isPending}>
          {t("add.submit")}
        </Button>
      </div>
    </form>
  );
}

function ScanList({ onDone }: { onDone: () => void }) {
  const qc = useQueryClient();
  const scan = useQuery({ queryKey: ["scan"], queryFn: api.scanInstances, gcTime: 0 });
  const [unchecked, setUnchecked] = useState<Set<string>>(new Set());
  const fresh = scan.data?.filter((f) => f.addedId === null) ?? [];
  const chosen = fresh.filter((f) => !unchecked.has(f.path));

  const add = useMutation({
    // One at a time; a failure on one folder shouldn't block the rest.
    mutationFn: async () => {
      const errors: string[] = [];
      let first: number | null = null;
      for (const f of chosen) {
        try {
          const { id } = await api.addInstance(f.path);
          first ??= id;
        } catch (e) {
          errors.push(`${f.name}: ${String(e)}`);
        }
      }
      if (first !== null) useUi.getState().selectInstance(first);
      await qc.invalidateQueries({ queryKey: ["instances"] });
      if (errors.length) throw new Error(errors.join("\n"));
    },
    onSuccess: onDone,
  });

  const toggle = (path: string) =>
    setUnchecked((s) => {
      const next = new Set(s);
      if (!next.delete(path)) next.add(path);
      return next;
    });

  if (scan.isPending) return <p className="text-sm text-muted">{t("scan.scanning")}</p>;
  if (scan.error) return <ErrorText>{String(scan.error)}</ErrorText>;

  return (
    <div className="space-y-3">
      {scan.data.length === 0 ? (
        <p className="text-sm text-muted">{t("scan.none")}</p>
      ) : (
        <ul className="-mx-1 max-h-80 space-y-0.5 overflow-y-auto">
          {scan.data.map((f) => (
            <li key={f.path}>
              <label
                className={`flex items-center gap-3 rounded-md px-1 py-1.5 ${f.addedId === null ? "hover:bg-raised" : "opacity-60"}`}
                title={f.path}
              >
                <input
                  type="checkbox"
                  className="size-4 accent-accent"
                  disabled={f.addedId !== null}
                  checked={f.addedId !== null || !unchecked.has(f.path)}
                  onChange={() => toggle(f.path)}
                />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm">{f.name}</span>
                  <span className="block truncate text-xs text-muted">
                    {t(`launcher.${f.launcher}`)} · {describe(f)}
                  </span>
                </span>
                {f.addedId !== null && <span className="text-xs text-muted">{t("scan.added")}</span>}
              </label>
            </li>
          ))}
        </ul>
      )}
      {add.error && <ErrorText>{add.error.message}</ErrorText>}
      <div className="flex justify-end gap-2 pt-2">
        <Button onClick={onDone}>{t("action.close")}</Button>
        {fresh.length > 0 && (
          <Button variant="primary" disabled={!chosen.length || add.isPending} onClick={() => add.mutate()}>
            {t("scan.submit", { n: chosen.length })}
          </Button>
        )}
      </div>
    </div>
  );
}

function EditForm({ instance, onDone }: { instance: Instance; onDone: () => void }) {
  const qc = useQueryClient();
  const [edit, setEdit] = useState<InstanceEdit>({
    name: instance.name,
    mcVersion: instance.mcVersion,
    loader: instance.loader,
    loaderVersion: instance.loaderVersion,
  });
  const refresh = () => qc.invalidateQueries({ queryKey: ["instances"] });
  const save = useMutation({
    mutationFn: () => api.updateInstance(instance.id, edit),
    onSuccess: () => refresh().then(onDone),
  });
  const redetect = useMutation({
    mutationFn: () => api.redetectInstance(instance.id),
    onSuccess: (i) => {
      setEdit({ name: i.name, mcVersion: i.mcVersion, loader: i.loader, loaderVersion: i.loaderVersion });
      return refresh();
    },
  });
  const remove = useMutation({
    mutationFn: async () => {
      if (!(await ask(t("edit.remove.confirm", { name: instance.name }), { kind: "warning" }))) return;
      await api.removeInstance(instance.id);
      useUi.getState().selectInstance(null);
      await refresh();
      onDone();
    },
  });
  const [iconState, setIcon] = useState({ url: instance.iconUrl, custom: instance.customIcon });
  const icon = useMutation({
    mutationFn: async (pick: boolean) => {
      let path: string | null = null;
      if (pick) {
        const f = await openDialog({
          filters: [{ name: t("edit.icon.images"), extensions: ["png", "jpg", "jpeg", "gif", "webp"] }],
        });
        if (typeof f !== "string") return;
        path = f;
      }
      const i = await api.setInstanceIcon(instance.id, path);
      setIcon({ url: i.iconUrl, custom: i.customIcon });
      await refresh();
    },
  });
  const error = save.error ?? redetect.error ?? remove.error ?? icon.error;
  const field = (key: "mcVersion" | "loaderVersion") => ({
    value: edit[key] ?? "",
    onChange: (e: ChangeEvent<HTMLInputElement>) => setEdit({ ...edit, [key]: e.target.value || null }),
  });

  return (
    <form
      className="space-y-4"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      <div className="flex items-center gap-3 rounded-lg bg-raised p-3">
        <button
          type="button"
          className="shrink-0 rounded-lg hover:opacity-80"
          title={t("edit.icon.change")}
          aria-label={t("edit.icon.change")}
          onClick={() => icon.mutate(true)}
        >
          <InstanceIcon name={instance.name} url={iconState.url} size="size-12" />
        </button>
        <div className="min-w-0 text-xs">
          <div className="text-muted">
            {t("edit.source")}: {t(`launcher.${instance.launcher}`)}
          </div>
          <div className="truncate" title={instance.path}>
            {instance.path}
          </div>
        </div>
        <div className="ml-auto flex shrink-0 flex-col gap-1.5">
          <Button onClick={() => icon.mutate(true)} disabled={icon.isPending}>
            {t("edit.icon.change")}
          </Button>
          {iconState.custom && (
            <button
              type="button"
              className="text-xs text-muted hover:text-fg"
              onClick={() => icon.mutate(false)}
            >
              {t("edit.icon.reset")}
            </button>
          )}
        </div>
        <Button
          className="shrink-0"
          onClick={() => revealItemInDir(instance.path)}
          disabled={instance.missing}
        >
          {t("edit.showFolder")}
        </Button>
      </div>

      <label className="block space-y-1">
        <span className="text-sm">{t("edit.name")}</span>
        <input
          value={edit.name}
          onChange={(e) => setEdit({ ...edit, name: e.target.value })}
          className={inputClass}
        />
        <span className="block text-xs text-muted">{t("edit.name.hint")}</span>
      </label>

      <div className="grid grid-cols-3 gap-3">
        <label className="space-y-1">
          <span className="text-sm">{t("edit.mcVersion")}</span>
          <input {...field("mcVersion")} placeholder="26.4" className={inputClass} />
        </label>
        <label className="space-y-1">
          <span className="text-sm">{t("edit.loader")}</span>
          <select
            value={edit.loader ?? ""}
            // Another loader's version number means nothing to this one.
            onChange={(e) =>
              setEdit({ ...edit, loader: (e.target.value || null) as Loader | null, loaderVersion: null })
            }
            className={inputClass}
          >
            <option value="">{t("edit.loader.unknown")}</option>
            {LOADERS.map((l) => (
              <option key={l} value={l}>
                {t(`loader.${l}`)}
              </option>
            ))}
          </select>
        </label>
        <label className="space-y-1">
          <span className="text-sm">{t("edit.loaderVersion")}</span>
          <LoaderVersionField
            loader={edit.loader}
            mcVersion={edit.mcVersion}
            value={edit.loaderVersion}
            onChange={(loaderVersion) => setEdit({ ...edit, loaderVersion })}
            input={field("loaderVersion")}
          />
        </label>
      </div>

      {instance.metaLocked && <p className="text-xs text-muted">{t("edit.locked")}</p>}
      {error && <ErrorText>{String(error)}</ErrorText>}

      <div className="flex flex-wrap gap-2 pt-2">
        <Button variant="danger" onClick={() => remove.mutate()}>
          {t("edit.remove")}
        </Button>
        <Button onClick={() => redetect.mutate()} disabled={redetect.isPending || instance.missing}>
          {t("edit.redetect")}
        </Button>
        <span className="flex-1" />
        <Button onClick={onDone}>{t("action.cancel")}</Button>
        <Button type="submit" variant="primary" disabled={!edit.name.trim() || save.isPending}>
          {t("action.save")}
        </Button>
      </div>
    </form>
  );
}

/** The versions of `loader` made for `mcVersion`; a text box when they can't be listed. */
function LoaderVersionField({
  loader,
  mcVersion,
  value,
  onChange,
  input,
}: {
  loader: Loader | null;
  mcVersion: string | null;
  value: string | null;
  onChange: (v: string | null) => void;
  input: { value: string; onChange: (e: ChangeEvent<HTMLInputElement>) => void };
}) {
  // Wait for typing to stop before asking for the list.
  const [mc, setMc] = useState(mcVersion);
  useEffect(() => {
    const id = setTimeout(() => setMc(mcVersion), 400);
    return () => clearTimeout(id);
  }, [mcVersion]);
  const enabled = !!loader && loader !== "vanilla" && !!mc;
  const list = useQuery({
    queryKey: ["loaderVersions", loader, mc],
    queryFn: () => api.listLoaderVersions(loader as Loader, mc as string),
    enabled,
    staleTime: 10 * 60_000,
  });

  if (loader === "vanilla") return <input disabled className={inputClass} />;
  if (!enabled || list.isError || list.data?.length === 0)
    return (
      <input {...input} placeholder={enabled ? t("edit.loaderVersion.none") : ""} className={inputClass} />
    );
  const versions = list.data ?? [];
  const known = value === null || versions.some((v) => v.version === value);
  return (
    <select
      value={value ?? ""}
      disabled={list.isPending}
      onChange={(e) => onChange(e.target.value || null)}
      className={inputClass}
    >
      <option value="">
        {list.isPending ? t("edit.loaderVersion.loading") : t("edit.loaderVersion.latest")}
      </option>
      {!known && value && <option value={value}>{value}</option>}
      {versions.map((v) => (
        <option key={v.version} value={v.version}>
          {v.stable ? v.version : t("edit.loaderVersion.beta", { version: v.version })}
        </option>
      ))}
    </select>
  );
}
