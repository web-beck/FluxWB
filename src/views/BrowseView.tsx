import { useEffect, useMemo, useRef, useState } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { Download, Heart } from "lucide-react";
import {
  api,
  CONTENT_KINDS,
  LOADERS,
  SORTS,
  type ContentKind,
  type Env,
  type InstallRoot,
  type Instance,
  type Loader,
  type SearchHit,
  type Sort,
} from "../lib/api";
import { compact, t } from "../lib/i18n";
import { useContent } from "../hooks/useContent";
import { Button, ErrorText, InstanceIcon, inputClass } from "../components/ui";
import { InstallDialog } from "../components/InstallDialog";
import { ProjectPage } from "./ProjectPage";

const selectClass = "rounded-md border border-line bg-bg px-2 py-1.5 text-sm";

function useDebounced<T>(value: T, ms: number) {
  const [v, setV] = useState(value);
  useEffect(() => {
    const id = setTimeout(() => setV(value), ms);
    return () => clearTimeout(id);
  }, [value, ms]);
  return v;
}

/** Project ids already in the instance, from the library scan. */
export function useInstalled(instanceId: number) {
  const { data } = useContent(instanceId).query;
  return useMemo(
    () => new Set((data?.items ?? []).flatMap((i) => (i.remote ? [i.remote.projectId] : []))),
    [data],
  );
}

export function BrowseView({ instance }: { instance: Instance }) {
  const [kind, setKind] = useState<ContentKind>("mod");
  const [text, setText] = useState("");
  const query = useDebounced(text.trim(), 300);
  const [mcVersion, setMcVersion] = useState(instance.mcVersion);
  const [loader, setLoader] = useState<Loader | null>(instance.loader === "vanilla" ? null : instance.loader);
  const [env, setEnv] = useState<Env>("any");
  const [sort, setSort] = useState<Sort>("relevance");
  const [categories, setCategories] = useState<string[]>([]);
  const [open, setOpen] = useState<SearchHit | null>(null);
  const [installing, setInstalling] = useState<InstallRoot[] | null>(null);
  const installed = useInstalled(instance.id);

  const versions = useQuery({
    queryKey: ["gameVersions"],
    queryFn: api.listGameVersions,
    staleTime: Infinity,
  });
  const tags = useQuery({
    queryKey: ["categories", kind],
    queryFn: () => api.listCategories(kind),
    staleTime: Infinity,
  });
  const results = useInfiniteQuery({
    queryKey: ["search", { kind, query, mcVersion, loader, env, sort, categories }],
    queryFn: ({ pageParam }) =>
      api.searchProjects({ query, kind, mcVersion, loader, categories, env, sort, offset: pageParam }),
    initialPageParam: 0,
    getNextPageParam: (last) =>
      last.offset + last.hits.length < last.total_hits ? last.offset + last.hits.length : undefined,
    staleTime: 5 * 60_000,
  });
  const hits = results.data?.pages.flatMap((p) => p.hits) ?? [];

  // Infinite scroll: load the next page when the end of the list comes into view.
  const sentinel = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = results;
  useEffect(() => {
    const el = sentinel.current;
    if (!el || !hasNextPage) return;
    const io = new IntersectionObserver((e) => {
      if (e[0]?.isIntersecting && !isFetchingNextPage) void fetchNextPage();
    });
    io.observe(el);
    return () => io.disconnect();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage]);

  const switchKind = (k: ContentKind) => {
    setKind(k);
    setCategories([]);
  };

  if (open) {
    return (
      <>
        <ProjectPage
          hit={open}
          instance={instance}
          installed={installed.has(open.project_id)}
          onBack={() => setOpen(null)}
          onInstall={(root) => setInstalling([root])}
        />
        <InstallDialog instance={instance} roots={installing} onClose={() => setInstalling(null)} />
      </>
    );
  }

  const groups = new Map<string, string[]>();
  for (const c of tags.data ?? []) groups.set(c.header, [...(groups.get(c.header) ?? []), c.name]);

  return (
    <div className="flex h-full flex-col">
      <div className="space-y-2 border-b border-line px-6 py-3">
        <div className="flex flex-wrap items-center gap-3">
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
                {t(`library.kind.${k}`)}
              </button>
            ))}
          </div>
          <input
            type="search"
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={t("browse.search")}
            aria-label={t("browse.search")}
            className={`${inputClass} min-w-48 flex-1`}
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <select
            aria-label={t("upgrade.target")}
            value={mcVersion ?? ""}
            onChange={(e) => setMcVersion(e.target.value || null)}
            className={selectClass}
          >
            <option value="">{t("browse.anyVersion")}</option>
            {mcVersion && !versions.data?.includes(mcVersion) && (
              <option value={mcVersion}>{mcVersion}</option>
            )}
            {versions.data?.map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </select>
          {kind === "mod" && (
            <select
              aria-label={t("edit.loader")}
              value={loader ?? ""}
              onChange={(e) => setLoader((e.target.value || null) as Loader | null)}
              className={selectClass}
            >
              <option value="">{t("browse.anyLoader")}</option>
              {LOADERS.filter((l) => l !== "vanilla").map((l) => (
                <option key={l} value={l}>
                  {t(`loader.${l}`)}
                </option>
              ))}
            </select>
          )}
          <select
            aria-label={t("browse.env")}
            value={env}
            onChange={(e) => setEnv(e.target.value as Env)}
            className={selectClass}
          >
            <option value="any">{t("browse.env.any")}</option>
            <option value="clientOnly">{t("browse.env.clientOnly")}</option>
            <option value="serverOnly">{t("browse.env.serverOnly")}</option>
          </select>
          <details className="relative">
            <summary className={`${selectClass} cursor-pointer list-none`}>
              {t("browse.categories", { n: categories.length })}
            </summary>
            <div className="absolute z-20 mt-1 max-h-80 w-64 overflow-y-auto rounded-md border border-line bg-surface p-3 shadow-xl">
              {[...groups].map(([header, names]) => (
                <fieldset key={header} className="mb-2">
                  <legend className="mb-1 text-xs font-medium text-muted capitalize">{header}</legend>
                  {names.map((name) => (
                    <label key={name} className="flex items-center gap-2 py-0.5 text-xs capitalize">
                      <input
                        type="checkbox"
                        className="size-3.5 accent-accent"
                        checked={categories.includes(name)}
                        onChange={(e) =>
                          setCategories((cs) =>
                            e.target.checked ? [...cs, name] : cs.filter((x) => x !== name),
                          )
                        }
                      />
                      {name.replaceAll("-", " ")}
                    </label>
                  ))}
                </fieldset>
              ))}
            </div>
          </details>
          <label className="ml-auto flex items-center gap-2 text-xs text-muted">
            {t("browse.sort")}
            <select value={sort} onChange={(e) => setSort(e.target.value as Sort)} className={selectClass}>
              {SORTS.map((s) => (
                <option key={s} value={s}>
                  {t(`browse.sort.${s}`)}
                </option>
              ))}
            </select>
          </label>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto px-4 py-2">
        {results.error && <ErrorText>{String(results.error)}</ErrorText>}
        {results.data && hits.length === 0 && (
          <p className="p-6 text-center text-sm text-muted">{t("browse.none")}</p>
        )}
        <ul>
          {hits.map((h) => (
            <li key={h.project_id} className="flex items-start gap-3 border-b border-line px-2 py-3">
              <button
                type="button"
                onClick={() => setOpen(h)}
                className="flex min-w-0 flex-1 items-start gap-3 text-left"
              >
                <InstanceIcon name={h.title} url={h.icon_url} size="size-12" />
                <div className="min-w-0">
                  <div className="flex items-baseline gap-2">
                    <span className="truncate font-medium">{h.title}</span>
                    <span className="shrink-0 text-xs text-muted">{t("browse.by", { name: h.author })}</span>
                  </div>
                  <p className="line-clamp-2 text-xs text-muted">{h.description}</p>
                  <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-muted">
                    <span className="flex items-center gap-1">
                      <Download className="size-3" aria-hidden />
                      {compact.format(h.downloads)}
                    </span>
                    <span className="flex items-center gap-1">
                      <Heart className="size-3" aria-hidden />
                      {compact.format(h.follows)}
                    </span>
                    {h.server_side === "unsupported" && (
                      <span className="rounded bg-raised px-1.5 py-0.5">{t("library.side.client")}</span>
                    )}
                    {h.categories.slice(0, 4).map((c) => (
                      <span key={c} className="capitalize">
                        {c.replaceAll("-", " ")}
                      </span>
                    ))}
                  </div>
                </div>
              </button>
              {installed.has(h.project_id) ? (
                <span className="shrink-0 px-3 py-1.5 text-xs text-muted">{t("browse.installed")}</span>
              ) : (
                <Button
                  className="shrink-0"
                  onClick={() => setInstalling([{ projectId: h.project_id, versionId: null }])}
                >
                  {t("browse.install")}
                </Button>
              )}
            </li>
          ))}
        </ul>
        <div ref={sentinel} className="h-8" />
        {(results.isFetching || isFetchingNextPage) && (
          <p className="pb-4 text-center text-xs text-muted">{t("browse.loading")}</p>
        )}
      </div>
      <InstallDialog instance={instance} roots={installing} onClose={() => setInstalling(null)} />
    </div>
  );
}
