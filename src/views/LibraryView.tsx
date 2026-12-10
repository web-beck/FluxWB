import { useMemo, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { ask } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { join } from "@tauri-apps/api/path";
import { Download, ExternalLink, FolderOpen, Link2, RefreshCw, Trash2, Unlink, Upload } from "lucide-react";
import {
  api,
  CONTENT_DIRS,
  CONTENT_KINDS,
  type ContentItem,
  type ContentKind,
  type Instance,
} from "../lib/api";
import { t } from "../lib/i18n";
import {
  author,
  displayName,
  sourceLabel,
  useContent,
  useJobProgress,
  usePatchContent,
  versionLabel,
} from "../hooks/useContent";
import { Button, ErrorText, IconButton, InstanceIcon, Progress, Switch, inputClass } from "../components/ui";
import { Modal } from "../components/Modal";
import { ProblemsBanner } from "../components/ProblemsBanner";
import { ExportDialog, ImportDialog } from "../components/TransferDialogs";

export function LibraryView({ instance }: { instance: Instance }) {
  const { query, refresh, jobId, cancel } = useContent(instance.id);
  const progress = useJobProgress(jobId);
  const patch = usePatchContent(instance.id);
  const [kind, setKind] = useState<ContentKind>("mod");
  const [search, setSearch] = useState("");
  const [sortDesc, setSortDesc] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [linking, setLinking] = useState<ContentItem | null>(null);
  const [transfer, setTransfer] = useState<"export" | "import" | null>(null);

  const items = useMemo(() => query.data?.items ?? [], [query.data]);
  const shown = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter(
      (i) =>
        i.kind === kind &&
        (!q || [displayName(i), author(i), i.fileName].some((s) => s.toLowerCase().includes(q))),
    );
    list.sort((a, b) => displayName(a).localeCompare(displayName(b)) * (sortDesc ? -1 : 1));
    return list;
  }, [items, kind, search, sortDesc]);
  const chosen = shown.filter((i) => selected.has(i.fileName));

  const switchKind = (k: ContentKind) => {
    setKind(k);
    setSelected(new Set());
  };

  const toggle = useMutation({
    mutationFn: async ({ list, enabled }: { list: ContentItem[]; enabled: boolean }) => {
      const names = list.filter((i) => i.enabled !== enabled).map((i) => i.fileName);
      await api.setContentEnabled(instance.id, kind, names, enabled);
      return { names, enabled };
    },
    onSuccess: ({ names, enabled }) => {
      const rename = (n: string) => (enabled ? n.replace(/\.disabled$/, "") : `${n}.disabled`);
      patch((all) =>
        all.map((i) =>
          i.kind === kind && names.includes(i.fileName) ? { ...i, enabled, fileName: rename(i.fileName) } : i,
        ),
      );
      setSelected((s) => new Set([...s].map((n) => (names.includes(n) ? rename(n) : n))));
    },
  });

  const trash = useMutation({
    mutationFn: async (list: ContentItem[]) => {
      const names = list.map((i) => i.fileName);
      const preview = names.slice(0, 12).join("\n") + (names.length > 12 ? "\n…" : "");
      const ok = await ask(t("library.trash.confirm", { n: names.length, files: preview }), {
        kind: "warning",
      });
      if (!ok) return [];
      await api.trashContent(instance.id, kind, names);
      return names;
    },
    onSuccess: (names) => {
      patch((all) => all.filter((i) => !(i.kind === kind && names.includes(i.fileName))));
      setSelected(new Set());
    },
  });

  const unlink = useMutation({
    mutationFn: (i: ContentItem) => api.githubUnlink(i.sha1),
    onSuccess: () => void query.refetch(),
  });

  const showInFolder = async (i: ContentItem) =>
    revealItemInDir(await join(instance.path, CONTENT_DIRS[i.kind], i.fileName));

  const busy = query.isFetching || refresh.isPending;
  const error = query.error ?? refresh.error ?? toggle.error ?? trash.error ?? unlink.error;

  return (
    <div className="flex h-full flex-col">
      <div className="flex flex-wrap items-center gap-3 border-b border-line px-6 py-3">
        <div role="tablist" className="flex gap-1">
          {CONTENT_KINDS.map((k) => (
            <button
              key={k}
              type="button"
              role="tab"
              aria-selected={kind === k}
              onClick={() => switchKind(k)}
              className={`rounded-md px-3 py-1.5 text-sm ${kind === k ? "bg-raised font-medium" : "text-muted hover:text-fg"}`}
            >
              {t(`library.kind.${k}`)}{" "}
              <span className="text-xs text-muted">{items.filter((i) => i.kind === k).length}</span>
            </button>
          ))}
        </div>
        <input
          type="search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder={t("library.search")}
          aria-label={t("library.search")}
          className={`${inputClass} ml-auto max-w-64`}
        />
        <Button onClick={() => setTransfer("import")}>
          <Download className="mr-1.5 inline size-3.5" aria-hidden />
          {t("import.button")}
        </Button>
        <Button onClick={() => setTransfer("export")}>
          <Upload className="mr-1.5 inline size-3.5" aria-hidden />
          {t("export.button")}
        </Button>
        <Button onClick={() => refresh.mutate()} disabled={busy}>
          <RefreshCw className={`mr-1.5 inline size-3.5 ${busy ? "animate-spin" : ""}`} aria-hidden />
          {t("library.refresh")}
        </Button>
      </div>

      {busy && (
        <div className="border-b border-line px-6 py-2">
          <Progress
            done={progress?.done ?? 0}
            total={progress?.total ?? 0}
            label={progress?.label || (progress ? t("library.identifying") : t("library.scanning"))}
            onCancel={cancel}
          />
        </div>
      )}
      {query.data?.warning && (
        <p className="border-b border-line bg-raised px-6 py-2 text-xs text-muted">
          {query.data.offline ? t("library.offline") : t("library.warning", { message: query.data.warning })}
        </p>
      )}
      <ProblemsBanner instance={instance} stamp={query.dataUpdatedAt} />
      {error && (
        <div className="px-6 pt-3">
          <ErrorText>{String(error)}</ErrorText>
        </div>
      )}

      <div className="flex-1 overflow-y-auto px-4 py-2">
        {query.data && shown.length === 0 && (
          <p className="p-6 text-center text-sm text-muted">
            {t(search ? "library.noMatch" : "library.empty")}
          </p>
        )}
        {shown.length > 0 && (
          <table className="w-full border-separate border-spacing-0 text-sm">
            <thead className="sticky top-0 z-10 bg-bg text-left text-xs text-muted">
              <tr>
                <th className="w-8 py-2 pl-2">
                  <input
                    type="checkbox"
                    aria-label={t("library.selectAll")}
                    className="size-4 accent-accent"
                    checked={chosen.length === shown.length}
                    onChange={(e) =>
                      setSelected(new Set(e.target.checked ? shown.map((i) => i.fileName) : []))
                    }
                  />
                </th>
                <th className="py-2 pl-2 font-medium">
                  <button type="button" onClick={() => setSortDesc(!sortDesc)} className="hover:text-fg">
                    {t("library.col.name")} {sortDesc ? "↓" : "↑"}
                  </button>
                </th>
                <th className="py-2 font-medium">{t("library.col.version")}</th>
                <th className="py-2 font-medium">{t("library.col.source")}</th>
                <th className="w-14 py-2 font-medium">{t("library.col.enabled")}</th>
                <th className="w-28" />
              </tr>
            </thead>
            <tbody>
              {shown.map((i) => (
                <Row
                  key={i.fileName}
                  item={i}
                  selected={selected.has(i.fileName)}
                  onSelect={(on) =>
                    setSelected((s) => {
                      const next = new Set(s);
                      if (on) next.add(i.fileName);
                      else next.delete(i.fileName);
                      return next;
                    })
                  }
                  onToggle={() => toggle.mutate({ list: [i], enabled: !i.enabled })}
                  onTrash={() => trash.mutate([i])}
                  onShow={() => showInFolder(i)}
                  onLink={() => setLinking(i)}
                  onUnlink={() => unlink.mutate(i)}
                />
              ))}
            </tbody>
          </table>
        )}
      </div>

      {chosen.length > 0 && (
        <div className="flex items-center gap-2 border-t border-line bg-surface px-6 py-3">
          <span className="mr-auto text-sm">{t("library.selected", { n: chosen.length })}</span>
          <Button onClick={() => toggle.mutate({ list: chosen, enabled: true })}>
            {t("library.enable")}
          </Button>
          <Button onClick={() => toggle.mutate({ list: chosen, enabled: false })}>
            {t("library.disable")}
          </Button>
          <Button variant="danger" onClick={() => trash.mutate(chosen)}>
            {t("library.trash")}
          </Button>
          <Button onClick={() => setSelected(new Set())}>{t("action.selectNone")}</Button>
        </div>
      )}
      <ExportDialog instance={instance} open={transfer === "export"} onClose={() => setTransfer(null)} />
      <ImportDialog instance={instance} open={transfer === "import"} onClose={() => setTransfer(null)} />
      <LinkDialog
        instance={instance}
        item={linking}
        onClose={() => setLinking(null)}
        onLinked={() => {
          setLinking(null);
          void query.refetch();
        }}
      />
    </div>
  );
}

/** Links an unidentified mod to a GitHub repo so its releases are checked for updates. */
function LinkDialog({
  instance,
  item,
  onClose,
  onLinked,
}: {
  instance: Instance;
  item: ContentItem | null;
  onClose: () => void;
  onLinked: () => void;
}) {
  const [url, setUrl] = useState("");
  const [pattern, setPattern] = useState("");
  const link = useMutation({
    mutationFn: () => api.githubLink(instance.id, item?.fileName ?? "", url.trim(), pattern),
    onSuccess: onLinked,
  });
  return (
    <Modal
      open={item !== null}
      onClose={onClose}
      title={t("github.link.title", { name: item?.fileName ?? "" })}
    >
      <form
        className="space-y-3"
        onSubmit={(e) => {
          e.preventDefault();
          link.mutate();
        }}
      >
        <p className="text-sm text-muted">{t("github.link.help")}</p>
        <label className="block text-xs text-muted">
          {t("github.url")}
          <input
            required
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="https://github.com/owner/repo"
            className={`${inputClass} mt-1`}
          />
        </label>
        <label className="block text-xs text-muted">
          {t("github.pattern")}
          <input
            value={pattern}
            onChange={(e) => setPattern(e.target.value)}
            placeholder={t("github.pattern.placeholder")}
            className={`${inputClass} mt-1 font-mono`}
          />
        </label>
        {link.error && <ErrorText>{String(link.error)}</ErrorText>}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("action.cancel")}</Button>
          <Button variant="primary" type="submit" disabled={link.isPending}>
            {t("github.link")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}

function Row({
  item: i,
  selected,
  onSelect,
  onToggle,
  onTrash,
  onShow,
  onLink,
  onUnlink,
}: {
  item: ContentItem;
  selected: boolean;
  onSelect: (on: boolean) => void;
  onToggle: () => void;
  onTrash: () => void;
  onShow: () => void;
  onLink: () => void;
  onUnlink: () => void;
}) {
  const name = displayName(i);
  const url = i.remote?.url;
  const side = i.jar?.side ?? (i.remote?.serverSide === "unsupported" ? "client" : null);
  return (
    <tr className={`group ${i.enabled ? "" : "opacity-55"}`}>
      <td className="border-b border-line py-2 pl-2">
        <input
          type="checkbox"
          aria-label={t("library.select", { name })}
          className="size-4 accent-accent"
          checked={selected}
          onChange={(e) => onSelect(e.target.checked)}
        />
      </td>
      <td className="border-b border-line py-2 pl-2">
        <div className="flex min-w-0 items-center gap-3">
          <InstanceIcon name={name} url={i.remote?.iconUrl ?? i.jar?.icon ?? null} />
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <span className="truncate font-medium">{name}</span>
              {side === "client" && (
                <span className="shrink-0 rounded bg-raised px-1.5 py-0.5 text-[10px] text-muted">
                  {t("library.side.client")}
                </span>
              )}
            </div>
            <div className="truncate text-xs text-muted">{author(i)}</div>
          </div>
        </div>
      </td>
      <td className="max-w-56 border-b border-line py-2 pr-3">
        <div className="truncate">{versionLabel(i)}</div>
        <div className="truncate text-xs text-muted" title={i.fileName}>
          {i.fileName}
        </div>
      </td>
      <td
        className="border-b border-line py-2 text-xs text-muted"
        title={i.remote ? undefined : t("library.unknownHint")}
      >
        {sourceLabel(i)}
      </td>
      <td className="border-b border-line py-2">
        <Switch checked={i.enabled} onChange={onToggle} label={t("library.toggle", { name })} />
      </td>
      <td className="border-b border-line py-2 pr-2">
        <div className="flex justify-end gap-0.5 opacity-0 group-focus-within:opacity-100 group-hover:opacity-100">
          {url && (
            <IconButton label={t("library.website")} onClick={() => openUrl(url)}>
              <ExternalLink />
            </IconButton>
          )}
          {i.kind === "mod" && !i.remote && (
            <IconButton label={t("github.link")} onClick={onLink}>
              <Link2 />
            </IconButton>
          )}
          {i.remote?.source === "github" && (
            <IconButton label={t("github.unlink")} onClick={onUnlink}>
              <Unlink />
            </IconButton>
          )}
          <IconButton label={t("library.showFolder")} onClick={onShow}>
            <FolderOpen />
          </IconButton>
          <IconButton label={t("library.trash")} onClick={onTrash}>
            <Trash2 />
          </IconButton>
        </div>
      </td>
    </tr>
  );
}
