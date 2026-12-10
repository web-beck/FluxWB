import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowLeft, ChevronDown, ChevronRight, ExternalLink } from "lucide-react";
import {
  api,
  type ContentKind,
  type Hit,
  type InstallRoot,
  type Instance,
  type VersionInfo,
} from "../lib/api";
import { compact, t } from "../lib/i18n";
import { Markdown } from "../components/Markdown";
import { Button, ErrorText, IconButton, InstanceIcon } from "../components/ui";

type Tab = "description" | "gallery" | "versions";

export function ProjectPage({
  hit,
  instance,
  installed,
  onBack,
  onInstall,
}: {
  hit: Hit;
  instance: Instance;
  installed: boolean;
  onBack: () => void;
  onInstall: (root: InstallRoot) => void;
}) {
  const [tab, setTab] = useState<Tab>("description");
  const project = useQuery({
    queryKey: ["project", hit.source, hit.id],
    queryFn: () => api.getProject(hit.source, hit.id),
  });
  const p = project.data;
  const blocked = p?.blocked ?? false;

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-3 border-b border-line px-6 py-3">
        <IconButton label={t("browse.back")} onClick={onBack}>
          <ArrowLeft />
        </IconButton>
        <InstanceIcon name={hit.title} url={hit.iconUrl} size="size-12" />
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-base font-semibold">{hit.title}</h2>
          <p className="truncate text-xs text-muted">
            {(p?.hit.author ?? hit.author) && `${t("browse.by", { name: p?.hit.author ?? hit.author })} · `}
            {compact.format(hit.downloads)} {t("browse.downloads")} · {t(`source.${hit.source}`)}
            {hit.clientOnly && ` · ${t("browse.side.client")}`}
          </p>
        </div>
        <IconButton label={t("library.website")} onClick={() => void openUrl(hit.url)}>
          <ExternalLink />
        </IconButton>
        {installed ? (
          <span className="px-3 text-xs text-muted">{t("browse.installed")}</span>
        ) : blocked ? (
          <Button onClick={() => void openUrl(hit.url)} title={t("browse.blocked.hint")}>
            {t("browse.blocked", { source: t(`source.${hit.source}`) })}
          </Button>
        ) : (
          <Button
            variant="primary"
            onClick={() => onInstall({ source: hit.source, projectId: hit.id, versionId: null })}
          >
            {t("browse.install")}
          </Button>
        )}
      </div>
      <div role="tablist" className="flex gap-1 border-b border-line px-6 py-2">
        {(["description", "gallery", "versions"] as const).map((k) => (
          <button
            key={k}
            type="button"
            role="tab"
            aria-selected={tab === k}
            onClick={() => setTab(k)}
            className={`rounded-md px-3 py-1.5 text-sm ${tab === k ? "bg-raised font-medium" : "text-muted hover:text-fg"}`}
          >
            {t(`project.${k}`)}
            {k === "gallery" && p ? ` ${p.gallery.length}` : ""}
          </button>
        ))}
      </div>
      <div className="flex-1 overflow-y-auto px-6 py-4">
        {project.error && <ErrorText>{String(project.error)}</ErrorText>}
        {tab === "description" && p && <Markdown source={p.body} className="max-w-3xl text-sm" />}
        {tab === "gallery" && p && (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(16rem,1fr))] gap-3">
            {p.gallery.length === 0 && <p className="text-sm text-muted">{t("project.noGallery")}</p>}
            {p.gallery.map((g) => (
              <figure key={g.url} className="overflow-hidden rounded-lg border border-line">
                <img
                  src={g.url}
                  alt={g.title ?? ""}
                  loading="lazy"
                  className="aspect-video w-full object-cover"
                />
                {g.title && <figcaption className="px-2 py-1 text-xs text-muted">{g.title}</figcaption>}
              </figure>
            ))}
          </div>
        )}
        {tab === "versions" && (
          <Versions
            hit={hit}
            kind={hit.kind ?? "mod"}
            instance={instance}
            installed={installed}
            onInstall={onInstall}
          />
        )}
      </div>
    </div>
  );
}

function Versions({
  hit,
  kind,
  instance,
  installed,
  onInstall,
}: {
  hit: Hit;
  kind: ContentKind;
  instance: Instance;
  installed: boolean;
  onInstall: (root: InstallRoot) => void;
}) {
  const [all, setAll] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const mc = all ? null : instance.mcVersion;
  const loader = all || instance.loader === "vanilla" ? null : instance.loader;
  const versions = useQuery({
    queryKey: ["projectVersions", hit.source, hit.id, mc, loader],
    queryFn: () => api.listProjectVersions(hit.source, hit.id, kind, mc, loader),
  });

  return (
    <div className="max-w-4xl">
      <label className="mb-3 flex items-center gap-2 text-xs text-muted">
        <input
          type="checkbox"
          className="size-4 accent-accent"
          checked={all}
          onChange={(e) => setAll(e.target.checked)}
        />
        {t("project.allVersions")}
      </label>
      {versions.error && <ErrorText>{String(versions.error)}</ErrorText>}
      {versions.data?.length === 0 && <p className="text-sm text-muted">{t("project.noVersions")}</p>}
      <ul>
        {versions.data?.map((v) => (
          <li key={v.id} className="border-b border-line py-2">
            <div className="flex items-center gap-3">
              <IconButton
                label={t(open === v.id ? "updates.hideChangelog" : "updates.showChangelog")}
                onClick={() => setOpen(open === v.id ? null : v.id)}
              >
                {open === v.id ? <ChevronDown /> : <ChevronRight />}
              </IconButton>
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 text-sm">
                  <span className="truncate font-medium">{v.versionNumber}</span>
                  {v.versionType !== "release" && (
                    <span className="rounded bg-raised px-1.5 py-0.5 text-[10px] text-muted">
                      {t(`settings.channel.${v.versionType}`)}
                    </span>
                  )}
                </div>
                <div className="truncate text-xs text-muted">
                  {new Date(v.datePublished).toLocaleDateString()} · {v.loaders.join(", ")} ·{" "}
                  {v.gameVersions.slice(-4).join(", ")}
                </div>
              </div>
              {!installed &&
                (v.downloadUrl ? (
                  <Button
                    onClick={() => onInstall({ source: hit.source, projectId: hit.id, versionId: v.id })}
                  >
                    {t("browse.install")}
                  </Button>
                ) : (
                  <Button onClick={() => void openUrl(hit.url)} title={t("browse.blocked.hint")}>
                    {t("browse.blocked", { source: t(`source.${hit.source}`) })}
                  </Button>
                ))}
            </div>
            {open === v.id && <VersionDetails v={v} />}
          </li>
        ))}
      </ul>
    </div>
  );
}

function VersionDetails({ v }: { v: VersionInfo }) {
  const ids = v.deps.map((d) => d.projectId).filter(Boolean);
  const names = useQuery({
    queryKey: ["projects", v.source, ids],
    queryFn: () => api.getProjects(v.source, ids),
    enabled: ids.length > 0,
    staleTime: Infinity,
  });
  const changelog = useQuery({
    queryKey: ["changelog", v.source, v.id],
    queryFn: () => api.getChangelog(v.source, v.projectId, v.id),
    // Modrinth sends changelogs with the version; CurseForge needs a separate call.
    enabled: v.changelog === null && v.source === "curseforge",
    staleTime: Infinity,
  });
  const title = (id: string) => names.data?.find((p) => p.id === id)?.title ?? id;
  const text = (v.changelog ?? changelog.data ?? "").trim();

  return (
    <div className="mt-2 ml-11 space-y-2 rounded-md bg-surface p-3 text-xs">
      {v.deps.length > 0 && (
        <ul className="space-y-0.5">
          {v.deps
            .filter((d) => d.projectId)
            .map((d) => (
              <li key={d.projectId}>
                <span className="text-muted">{t(`project.dep.${d.kind}`)}:</span> {title(d.projectId)}
              </li>
            ))}
        </ul>
      )}
      {changelog.error && <ErrorText>{String(changelog.error)}</ErrorText>}
      {text ? (
        <Markdown source={text} />
      ) : (
        !changelog.isFetching && <p className="text-muted">{t("updates.noChangelog")}</p>
      )}
    </div>
  );
}
