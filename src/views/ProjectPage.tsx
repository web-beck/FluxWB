import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowLeft, ChevronDown, ChevronRight, ExternalLink } from "lucide-react";
import {
  api,
  type ContentKind,
  type InstallRoot,
  type Instance,
  type ModrinthVersion,
  type SearchHit,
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
  hit: SearchHit;
  instance: Instance;
  installed: boolean;
  onBack: () => void;
  onInstall: (root: InstallRoot) => void;
}) {
  const [tab, setTab] = useState<Tab>("description");
  const project = useQuery({
    queryKey: ["project", hit.project_id],
    queryFn: () => api.getProject(hit.project_id),
  });
  const p = project.data;
  const url = `https://modrinth.com/${hit.project_type}/${hit.slug}`;

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-3 border-b border-line px-6 py-3">
        <IconButton label={t("browse.back")} onClick={onBack}>
          <ArrowLeft />
        </IconButton>
        <InstanceIcon name={hit.title} url={hit.icon_url} size="size-12" />
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-base font-semibold">{hit.title}</h2>
          <p className="truncate text-xs text-muted">
            {t("browse.by", { name: hit.author })} · {compact.format(hit.downloads)} {t("browse.downloads")} ·{" "}
            {t(`browse.side.${hit.server_side === "unsupported" ? "client" : "any"}`)}
          </p>
        </div>
        <IconButton label={t("library.website")} onClick={() => void openUrl(url)}>
          <ExternalLink />
        </IconButton>
        {installed ? (
          <span className="px-3 text-xs text-muted">{t("browse.installed")}</span>
        ) : (
          <Button variant="primary" onClick={() => onInstall({ projectId: hit.project_id, versionId: null })}>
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
            projectId={hit.project_id}
            kind={kindOf(hit.project_type)}
            instance={instance}
            installed={installed}
            onInstall={onInstall}
          />
        )}
      </div>
    </div>
  );
}

const kindOf = (projectType: string): ContentKind =>
  projectType === "resourcepack" ? "resourcepack" : projectType === "shader" ? "shader" : "mod";

function Versions({
  projectId,
  kind,
  instance,
  installed,
  onInstall,
}: {
  projectId: string;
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
    queryKey: ["projectVersions", projectId, mc, loader],
    queryFn: () => api.listProjectVersions(projectId, kind, mc, loader),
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
                  <span className="truncate font-medium">{v.version_number}</span>
                  {v.version_type !== "release" && (
                    <span className="rounded bg-raised px-1.5 py-0.5 text-[10px] text-muted">
                      {t(`settings.channel.${v.version_type}`)}
                    </span>
                  )}
                </div>
                <div className="truncate text-xs text-muted">
                  {new Date(v.date_published).toLocaleDateString()} · {v.loaders.join(", ")} ·{" "}
                  {v.game_versions.slice(-4).join(", ")}
                </div>
              </div>
              {!installed && (
                <Button onClick={() => onInstall({ projectId, versionId: v.id })}>
                  {t("browse.install")}
                </Button>
              )}
            </div>
            {open === v.id && <VersionDetails v={v} />}
          </li>
        ))}
      </ul>
    </div>
  );
}

function VersionDetails({ v }: { v: ModrinthVersion }) {
  const deps = v.dependencies.filter((d) => d.project_id && d.dependency_type !== "embedded");
  const ids = deps.map((d) => d.project_id as string);
  const names = useQuery({
    queryKey: ["projects", ids],
    queryFn: () => api.getProjects(ids),
    enabled: ids.length > 0,
    staleTime: Infinity,
  });
  const title = (id: string) => names.data?.find((p) => p.id === id)?.title ?? id;

  return (
    <div className="mt-2 ml-11 space-y-2 rounded-md bg-surface p-3 text-xs">
      {deps.length > 0 && (
        <ul className="space-y-0.5">
          {deps.map((d) => (
            <li key={d.project_id}>
              <span className="text-muted">{t(`project.dep.${d.dependency_type}`)}:</span>{" "}
              {title(d.project_id as string)}
            </li>
          ))}
        </ul>
      )}
      {v.changelog?.trim() ? (
        <Markdown source={v.changelog} />
      ) : (
        <p className="text-muted">{t("updates.noChangelog")}</p>
      )}
    </div>
  );
}
