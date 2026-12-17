import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { convertFileSrc } from "@tauri-apps/api/core";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ChevronLeft, ChevronRight, Copy, FolderOpen, Trash2 } from "lucide-react";
import { api, type Screenshot } from "../lib/api";
import { t } from "../lib/i18n";
import { useInstances } from "../hooks/useInstances";
import { ask } from "../components/ConfirmDialog";
import { Modal } from "../components/Modal";
import { Button, ErrorText } from "../components/ui";

const selectClass = "rounded-md border border-line bg-bg px-2 py-1.5 text-sm";

/** Screenshots from every instance, in one grid. */
export function ScreenshotsView() {
  const qc = useQueryClient();
  const shots = useQuery({ queryKey: ["screenshots"], queryFn: api.listScreenshots });
  const instances = useInstances().data ?? [];
  const [instanceId, setInstanceId] = useState<number | null>(null);
  const [oldest, setOldest] = useState(false);
  const [open, setOpen] = useState<number | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const list = (shots.data ?? []).filter((s) => instanceId === null || s.instanceId === instanceId);
  if (oldest) list.reverse();
  const current = open === null ? null : list[open];
  const nameOf = (s: Screenshot) => instances.find((i) => i.id === s.instanceId)?.name ?? "";

  const copy = useMutation({ mutationFn: copyImage, onSuccess: () => setNote(t("shots.copied")) });
  const trash = useMutation({
    mutationFn: async (s: Screenshot) => {
      if (!(await ask(t("shots.trash.confirm", { name: s.fileName }), { kind: "warning" }))) return false;
      await api.trashScreenshot(s.instanceId, s.fileName);
      return true;
    },
    onSuccess: (done) => {
      if (!done) return;
      setOpen(null);
      void qc.invalidateQueries({ queryKey: ["screenshots"] });
    },
  });
  const error = shots.error ?? copy.error ?? trash.error;

  return (
    <div className="mx-auto max-w-6xl space-y-4 px-6 py-5">
      <div className="flex flex-wrap items-center gap-3">
        <h2 className="mr-auto text-sm font-semibold">{t("shots.title")}</h2>
        <select
          aria-label={t("shots.filter")}
          className={selectClass}
          value={instanceId ?? ""}
          onChange={(e) => setInstanceId(e.target.value ? Number(e.target.value) : null)}
        >
          <option value="">{t("shots.all")}</option>
          {instances.map((i) => (
            <option key={i.id} value={i.id}>
              {i.name}
            </option>
          ))}
        </select>
        <select
          aria-label={t("shots.sort")}
          className={selectClass}
          value={oldest ? "oldest" : "newest"}
          onChange={(e) => setOldest(e.target.value === "oldest")}
        >
          <option value="newest">{t("shots.newest")}</option>
          <option value="oldest">{t("shots.oldest")}</option>
        </select>
        <Button onClick={() => void shots.refetch()}>{t("shots.refresh")}</Button>
      </div>
      {error && <ErrorText>{String(error)}</ErrorText>}
      {shots.data && list.length === 0 && (
        <p className="py-10 text-center text-sm text-muted">{t("shots.empty")}</p>
      )}
      <ul className="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-4">
        {list.map((s, n) => (
          <li key={s.path}>
            <button
              type="button"
              onClick={() => {
                setNote(null);
                setOpen(n);
              }}
              className="block w-full overflow-hidden rounded-lg border border-line bg-surface text-left hover:border-accent"
            >
              <img
                src={convertFileSrc(s.path)}
                alt={s.fileName}
                loading="lazy"
                className="aspect-video w-full bg-black object-cover"
              />
              <span className="block truncate px-2 py-1.5 text-xs text-muted">
                {nameOf(s)} · {new Date(s.takenAt).toLocaleString()}
              </span>
            </button>
          </li>
        ))}
      </ul>

      <Modal open={current !== null} onClose={() => setOpen(null)} title={current?.fileName ?? ""} wide>
        {current && open !== null && (
          <div
            className="space-y-3"
            onKeyDown={(e) => {
              if (e.key === "ArrowLeft" && open > 0) setOpen(open - 1);
              if (e.key === "ArrowRight" && open < list.length - 1) setOpen(open + 1);
            }}
          >
            <img
              src={convertFileSrc(current.path)}
              alt={current.fileName}
              className="max-h-[70vh] w-full object-contain"
            />
            <div className="flex flex-wrap items-center gap-2">
              <Button aria-label={t("shots.prev")} disabled={open === 0} onClick={() => setOpen(open - 1)}>
                <ChevronLeft className="size-4" aria-hidden />
              </Button>
              <Button
                aria-label={t("shots.next")}
                disabled={open === list.length - 1}
                onClick={() => setOpen(open + 1)}
              >
                <ChevronRight className="size-4" aria-hidden />
              </Button>
              <span className="mr-auto truncate text-xs text-muted">
                {nameOf(current)} · {new Date(current.takenAt).toLocaleString()}
                {note ? ` · ${note}` : ""}
              </span>
              <Button onClick={() => copy.mutate(current.path)} disabled={copy.isPending}>
                <Copy className="mr-1.5 inline size-3.5" aria-hidden />
                {t("shots.copy")}
              </Button>
              <Button onClick={() => void revealItemInDir(current.path)}>
                <FolderOpen className="mr-1.5 inline size-3.5" aria-hidden />
                {t("shots.reveal")}
              </Button>
              <Button variant="danger" onClick={() => trash.mutate(current)} disabled={trash.isPending}>
                <Trash2 className="mr-1.5 inline size-3.5" aria-hidden />
                {t("shots.trash")}
              </Button>
            </div>
          </div>
        )}
      </Modal>
    </div>
  );
}

/** Puts the image on the clipboard as a PNG (the only image type browsers can write). */
async function copyImage(path: string) {
  let blob = await (await fetch(convertFileSrc(path))).blob();
  if (blob.type !== "image/png") {
    const bitmap = await createImageBitmap(blob);
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    canvas.getContext("2d")?.drawImage(bitmap, 0, 0);
    blob = await canvas.convertToBlob({ type: "image/png" });
  }
  await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
}
