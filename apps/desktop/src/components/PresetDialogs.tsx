import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type ContentItem, type InstallRoot } from "../lib/api";
import { t } from "../lib/i18n";
import { Button, ErrorText, inputClass } from "./ui";
import { Modal } from "./Modal";

/** Saves the selected mods (those found on Modrinth or CurseForge) as a named preset. */
export function SavePresetDialog({ items, onClose }: { items: ContentItem[] | null; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const known = (items ?? []).flatMap((i) =>
    i.remote && i.remote.source !== "github"
      ? [{ source: i.remote.source, projectId: i.remote.projectId, title: i.remote.title }]
      : [],
  );
  const save = useMutation({
    mutationFn: () => api.savePreset(name, known),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["presets"] });
      setName("");
      onClose();
    },
  });
  return (
    <Modal open={items !== null} onClose={onClose} title={t("presets.save.title")}>
      <form
        className="space-y-3 text-sm"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <p className="text-muted">
          {t("presets.save.hint", { n: known.length, skipped: (items?.length ?? 0) - known.length })}
        </p>
        <label className="block text-xs text-muted">
          {t("presets.name")}
          <input
            required
            value={name}
            onChange={(e) => setName(e.target.value)}
            className={`${inputClass} mt-1`}
          />
        </label>
        {save.error && <ErrorText>{String(save.error)}</ErrorText>}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("action.cancel")}</Button>
          <Button variant="primary" type="submit" disabled={known.length === 0 || save.isPending}>
            {t("action.save")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}

/** Lists presets; installing one opens the install plan for this instance. */
export function PresetsDialog({
  open,
  onClose,
  onInstall,
}: {
  open: boolean;
  onClose: () => void;
  onInstall: (roots: InstallRoot[]) => void;
}) {
  const qc = useQueryClient();
  const presets = useQuery({ queryKey: ["presets"], queryFn: api.listPresets, enabled: open });
  const remove = useMutation({
    mutationFn: (id: number) => api.deletePreset(id),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["presets"] }),
  });
  return (
    <Modal open={open} onClose={onClose} title={t("presets.title")}>
      <div className="space-y-3 text-sm">
        {presets.data?.length === 0 && <p className="text-muted">{t("presets.empty")}</p>}
        <ul className="max-h-80 space-y-2 overflow-y-auto">
          {presets.data?.map((p) => (
            <li key={p.id} className="rounded-md border border-line p-2">
              <div className="flex items-center gap-2">
                <span className="mr-auto font-medium">{p.name}</span>
                <Button variant="danger" onClick={() => remove.mutate(p.id)}>
                  {t("presets.delete")}
                </Button>
                <Button
                  variant="primary"
                  onClick={() =>
                    onInstall(
                      p.items.map((i) => ({ source: i.source, projectId: i.projectId, versionId: null })),
                    )
                  }
                >
                  {t("browse.install")}
                </Button>
              </div>
              <p className="mt-1 text-xs text-muted">{p.items.map((i) => i.title).join(", ")}</p>
            </li>
          ))}
        </ul>
        {(presets.error ?? remove.error) && <ErrorText>{String(presets.error ?? remove.error)}</ErrorText>}
        <p className="text-xs text-muted">{t("presets.hint")}</p>
        <div className="flex justify-end">
          <Button onClick={onClose}>{t("action.close")}</Button>
        </div>
      </div>
    </Modal>
  );
}
