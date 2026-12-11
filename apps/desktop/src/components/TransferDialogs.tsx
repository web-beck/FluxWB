import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, type ExportFormat, type ImportResult, type Instance } from "../lib/api";
import { t } from "../lib/i18n";
import { useJobProgress } from "../hooks/useContent";
import { useUi } from "../store";
import { Button, ErrorText, Progress } from "./ui";
import { Modal } from "./Modal";

const FORMATS: { id: ExportFormat; ext: string }[] = [
  { id: "mrpack", ext: "mrpack" },
  { id: "json", ext: "json" },
  { id: "text", ext: "txt" },
  { id: "csv", ext: "csv" },
];

function useJob() {
  const [jobId, setJobId] = useState<string | null>(null);
  const progress = useJobProgress(jobId);
  const run = async <T,>(f: (id: string) => Promise<T>) => {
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

export function ExportDialog({
  instance,
  open: isOpen,
  onClose,
}: {
  instance: Instance;
  open: boolean;
  onClose: () => void;
}) {
  const [format, setFormat] = useState<ExportFormat>("mrpack");
  const [config, setConfig] = useState(false);
  const { jobId, progress, run } = useJob();
  const exp = useMutation({
    mutationFn: async () => {
      const ext = FORMATS.find((f) => f.id === format)?.ext ?? format;
      const path = await save({
        defaultPath: `${instance.name}.${ext}`,
        filters: [{ name: t(`export.format.${format}`), extensions: [ext] }],
      });
      if (!path) return false;
      await run((id) => api.exportInstance(instance.id, id, format, path, config));
      return true;
    },
    onSuccess: (done) => done && onClose(),
  });
  return (
    <Modal open={isOpen} onClose={onClose} title={t("export.title", { name: instance.name })}>
      <div className="space-y-3 text-sm">
        <fieldset className="space-y-1">
          <legend className="sr-only">{t("export.format")}</legend>
          {FORMATS.map((f) => (
            <label key={f.id} className="flex items-start gap-2">
              <input
                type="radio"
                name="export-format"
                className="mt-1 accent-accent"
                checked={format === f.id}
                onChange={() => setFormat(f.id)}
              />
              <span>
                {t(`export.format.${f.id}`)}
                <span className="block text-xs text-muted">{t(`export.format.${f.id}.hint`)}</span>
              </span>
            </label>
          ))}
        </fieldset>
        {format === "mrpack" && (
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              className="accent-accent"
              checked={config}
              onChange={(e) => setConfig(e.target.checked)}
            />
            {t("export.config")}
          </label>
        )}
        {jobId && (
          <Progress done={progress?.done ?? 0} total={progress?.total ?? 0} label={progress?.label ?? ""} />
        )}
        {exp.error && <ErrorText>{String(exp.error)}</ErrorText>}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("action.cancel")}</Button>
          <Button variant="primary" onClick={() => exp.mutate()} disabled={exp.isPending}>
            {t("export.save")}
          </Button>
        </div>
      </div>
    </Modal>
  );
}

export function ImportDialog({
  instance,
  open: isOpen,
  initialFile = null,
  onClose,
}: {
  instance: Instance;
  open: boolean;
  /** A pack dropped on the window. */
  initialFile?: string | null;
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const { selectInstance } = useUi();
  const [picked, setFile] = useState<string | null>(null);
  const file = picked ?? initialFile;
  const [result, setResult] = useState<ImportResult | null>(null);
  const { jobId, progress, run } = useJob();

  const pick = async () => {
    const f = await open({ filters: [{ name: t("import.modpacks"), extensions: ["mrpack", "zip"] }] });
    if (typeof f === "string") setFile(f);
  };
  const imp = useMutation({
    mutationFn: async (newFolder: boolean) => {
      if (!file) return null;
      let dir: string | null = null;
      if (newFolder) {
        const d = await open({ directory: true, title: t("import.pickFolder") });
        if (typeof d !== "string") return null;
        dir = d;
      }
      return run((id) => api.importMrpack(id, file, newFolder ? null : instance.id, dir));
    },
    onSuccess: (res) => {
      if (!res) return;
      setResult(res);
      void qc.invalidateQueries({ queryKey: ["instances"] });
      void qc.invalidateQueries({ queryKey: ["content", res.instanceId] });
      void qc.invalidateQueries({ queryKey: ["snapshots", res.instanceId] });
      if (res.instanceId !== instance.id) selectInstance(res.instanceId);
    },
  });
  const close = () => {
    setFile(null);
    setResult(null);
    imp.reset();
    onClose();
  };

  return (
    <Modal open={isOpen} onClose={close} title={t("import.title")}>
      <div className="space-y-3 text-sm">
        <div className="flex items-center gap-2">
          <Button onClick={() => void pick()}>{t("import.choose")}</Button>
          <span className="truncate text-xs text-muted">{file ?? t("import.none")}</span>
        </div>
        <p className="text-xs text-muted">{t("import.hint")}</p>
        {jobId && (
          <Progress done={progress?.done ?? 0} total={progress?.total ?? 0} label={progress?.label ?? ""} />
        )}
        {imp.error && <ErrorText>{String(imp.error)}</ErrorText>}
        {result && (
          <div role="status" className="rounded-md bg-raised p-2 text-xs">
            {t("import.done", { n: result.done })}
            {result.failed.map((f) => (
              <p key={f.fileName} className="text-danger">
                {f.fileName}: {f.error}
              </p>
            ))}
          </div>
        )}
        <div className="flex justify-end gap-2">
          <Button onClick={close}>{t(result ? "action.close" : "action.cancel")}</Button>
          {!result && (
            <>
              <Button onClick={() => imp.mutate(true)} disabled={!file || imp.isPending}>
                {t("import.newFolder")}
              </Button>
              <Button variant="primary" onClick={() => imp.mutate(false)} disabled={!file || imp.isPending}>
                {t("import.into", { name: instance.name })}
              </Button>
            </>
          )}
        </div>
      </div>
    </Modal>
  );
}
