import { useState } from "react";
import { useMutation, useQueries, useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Globe, Play } from "lucide-react";
import { api, type Favorite, type Instance, type NewsItem, type QuickPlay } from "../lib/api";
import { t } from "../lib/i18n";
import { ago } from "../lib/time";
import { describe, useInstances } from "../hooks/useInstances";
import { updatesQuery, usePendingCount } from "../hooks/useUpdates";
import { useGame } from "../hooks/useGame";
import { useUi } from "../store";
import { PlayButton } from "../components/PlayButton";
import { Markdown } from "../components/Markdown";
import { Modal } from "../components/Modal";
import { Button, ErrorText, InstanceIcon } from "../components/ui";
import { ServerRow } from "./ServersView";

/** Recent instances and worlds, update badges, favorite servers and Mojang's news. */
export function HomeView() {
  const instances = (useInstances().data ?? []).filter((i) => !i.missing);
  const recent = [...instances].sort((a, b) => (b.lastPlayed ?? 0) - (a.lastPlayed ?? 0)).slice(0, 4);
  return (
    <div className="mx-auto max-w-5xl space-y-8 px-6 py-6">
      <section>
        <h2 className="mb-3 text-sm font-semibold">{t("home.jump")}</h2>
        {recent.length === 0 ? (
          <p className="text-sm text-muted">{t("home.noInstances")}</p>
        ) : (
          <ul className="grid gap-3 sm:grid-cols-2">
            {recent.map((i) => (
              <RecentCard key={i.id} instance={i} />
            ))}
          </ul>
        )}
      </section>
      <Updates instances={instances} />
      <Favorites instances={instances} />
      <News />
    </div>
  );
}

/** Starts an instance (optionally straight into a world or server) and shows its console. */
function useQuickPlay() {
  const { selectInstance, setView } = useUi();
  return useMutation({
    mutationFn: async ({ instanceId, to }: { instanceId: number; to: QuickPlay }) => {
      selectInstance(instanceId);
      await api.launchInstance(instanceId, crypto.randomUUID(), to);
    },
    onSuccess: () => setView("console"),
  });
}

function RecentCard({ instance: i }: { instance: Instance }) {
  const { selectInstance, setView } = useUi();
  const pending = usePendingCount(i.id);
  const running = useGame((s) => s.running.has(i.id));
  const worlds = useQuery({
    queryKey: ["worlds", i.id],
    queryFn: () => api.listWorlds(i.id),
    staleTime: 60_000,
  });
  const world = [...(worlds.data ?? [])].sort((a, b) => (b.lastPlayed ?? 0) - (a.lastPlayed ?? 0))[0];
  const play = useQuickPlay();
  const open = () => {
    selectInstance(i.id);
    setView("library");
  };
  return (
    <li className="space-y-3 rounded-lg border border-line bg-surface p-4">
      <div className="flex items-center gap-3">
        <button
          type="button"
          onClick={open}
          className="shrink-0"
          aria-label={t("home.open", { name: i.name })}
        >
          <InstanceIcon name={i.name} url={i.iconUrl} size="size-12" />
        </button>
        <div className="min-w-0 flex-1">
          <button
            type="button"
            onClick={open}
            className="block max-w-full truncate text-left font-medium hover:underline"
          >
            {i.name}
          </button>
          <p className="truncate text-xs text-muted">
            {describe(i)}
            {i.lastPlayed ? ` · ${t("home.played", { when: ago(i.lastPlayed) })}` : ""}
          </p>
        </div>
        {pending > 0 && (
          <button
            type="button"
            onClick={() => {
              selectInstance(i.id);
              setView("updates");
            }}
            className="shrink-0 rounded-full bg-accent px-2 py-0.5 text-xs font-medium text-accent-fg"
          >
            {t("home.updates", { n: pending })}
          </button>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <PlayButton instance={i} />
        {world && !running && (
          <Button
            className="min-w-0"
            title={t("home.playWorld", { name: world.name })}
            disabled={play.isPending}
            onClick={() => play.mutate({ instanceId: i.id, to: { type: "world", folder: world.folder } })}
          >
            <Globe className="mr-1.5 inline size-3.5" aria-hidden />
            <span className="truncate">{world.name}</span>
          </Button>
        )}
      </div>
      {play.error && !String(play.error).includes("Cancelled") && <ErrorText>{String(play.error)}</ErrorText>}
    </li>
  );
}

/** Mod updates found by the last check of each instance, newest first, with changelogs. */
function Updates({ instances }: { instances: Instance[] }) {
  const { selectInstance, setView } = useUi();
  // These queries never fetch on their own (checks run on the Updates tab, at launch and on
  // schedule), so this only shows what the last checks found.
  const checks = useQueries({ queries: instances.map((i) => updatesQuery(i.id)) });
  const rows = checks
    .flatMap((c, n) =>
      (c.data?.updates ?? []).filter((u) => !u.pinned).map((u) => ({ instance: instances[n], u })),
    )
    .sort((a, b) => b.u.datePublished.localeCompare(a.u.datePublished))
    .slice(0, 6);
  if (rows.length === 0) return null;
  return (
    <section>
      <h2 className="mb-3 text-sm font-semibold">{t("home.modUpdates")}</h2>
      <ul className="divide-y divide-line rounded-lg border border-line bg-surface">
        {rows.map(({ instance, u }) => (
          <li key={`${instance.id}-${u.fileName}`} className="px-4 py-2.5">
            <div className="flex items-center gap-3">
              <InstanceIcon name={u.title} url={u.iconUrl} size="size-8" />
              <div className="min-w-0 flex-1">
                <p className="truncate text-sm">
                  {u.title}{" "}
                  <span className="text-xs text-muted">
                    {u.currentVersion} → {u.versionNumber}
                  </span>
                </p>
                <p className="truncate text-xs text-muted">{instance.name}</p>
              </div>
              <Button
                onClick={() => {
                  selectInstance(instance.id);
                  setView("updates");
                }}
              >
                {t("home.review")}
              </Button>
            </div>
            {u.changelog && (
              <details className="mt-1 ml-11">
                <summary className="cursor-pointer text-xs text-muted">{t("home.changelog")}</summary>
                <p className="mt-1 max-h-40 overflow-y-auto text-xs whitespace-pre-line">{u.changelog}</p>
              </details>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Favorites({ instances }: { instances: Instance[] }) {
  const favorites = useQuery({ queryKey: ["favoriteServers"], queryFn: api.listFavoriteServers });
  const play = useQuickPlay();
  const list = favorites.data ?? [];
  if (list.length === 0) return null;
  const name = (f: Favorite) => instances.find((i) => i.id === f.instanceId)?.name ?? "";
  return (
    <section>
      <h2 className="mb-3 text-sm font-semibold">{t("home.servers")}</h2>
      {play.error && !String(play.error).includes("Cancelled") && <ErrorText>{String(play.error)}</ErrorText>}
      <ul className="space-y-2">
        {list.map((f) => (
          <li
            key={`${f.instanceId}-${f.address}`}
            className="flex items-center gap-3 rounded-lg border border-line bg-surface px-4 py-3"
          >
            <ServerRow server={{ name: f.name, address: f.address, icon: null }} />
            <Button
              variant="primary"
              title={t("home.joinWith", { name: name(f) })}
              disabled={play.isPending}
              onClick={() =>
                play.mutate({ instanceId: f.instanceId, to: { type: "server", address: f.address } })
              }
            >
              <Play className="mr-1.5 inline size-3.5" aria-hidden />
              {t("servers.join")}
            </Button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function News() {
  const news = useQuery({ queryKey: ["news"], queryFn: api.minecraftNews, staleTime: 30 * 60_000 });
  const [notes, setNotes] = useState<NewsItem | null>(null);
  return (
    <section>
      <h2 className="mb-3 text-sm font-semibold">{t("home.news")}</h2>
      {news.isPending && <p className="text-sm text-muted">{t("home.loading")}</p>}
      {news.error && <ErrorText>{String(news.error)}</ErrorText>}
      <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {news.data?.map((n) => (
          <li key={n.id}>
            <button
              type="button"
              onClick={() => (n.url ? void openUrl(n.url) : setNotes(n))}
              className="flex h-full w-full flex-col overflow-hidden rounded-lg border border-line bg-surface text-left hover:border-accent"
            >
              {n.image && (
                <img src={n.image} alt="" className="aspect-[3/2] w-full object-cover" loading="lazy" />
              )}
              <span className="space-y-1 p-3">
                <span className="block text-xs text-muted">
                  {t(`home.kind.${n.kind}`)} · {n.date}
                </span>
                <span className="block text-sm font-medium">{n.title}</span>
                <span className="line-clamp-3 block text-xs text-muted">{n.text}</span>
              </span>
            </button>
          </li>
        ))}
      </ul>
      <Modal open={notes !== null} onClose={() => setNotes(null)} title={notes?.title ?? ""}>
        {notes && <PatchNotes id={notes.id} />}
      </Modal>
    </section>
  );
}

function PatchNotes({ id }: { id: string }) {
  const body = useQuery({
    queryKey: ["patchNotes", id],
    queryFn: () => api.patchNotes(id),
    staleTime: Infinity,
  });
  if (body.error) return <ErrorText>{String(body.error)}</ErrorText>;
  if (!body.data) return <p className="text-sm text-muted">{t("home.loading")}</p>;
  return <Markdown source={body.data} className="max-h-[60vh] overflow-y-auto text-sm" />;
}
