import { useQuery } from "@tanstack/react-query";
import { api, type ContentKind, type Hit, type Instance } from "../lib/api";
import { t } from "../lib/i18n";
import { HitCard } from "../components/HitCard";
import { ErrorText } from "../components/ui";
import { projectKey } from "./BrowseView";

/** The Browse landing page: suggestions for this instance, from Modrinth. */
export function Recommendations({
  instance,
  kind,
  installed,
  onOpen,
  onInstall,
}: {
  instance: Instance;
  kind: ContentKind;
  installed: Set<string>;
  onOpen: (h: Hit) => void;
  onInstall: (h: Hit) => void;
}) {
  const recs = useQuery({
    queryKey: ["recommendations", instance.id, kind],
    queryFn: () => api.recommendations(instance.id, crypto.randomUUID(), kind),
    staleTime: 10 * 60_000,
  });
  if (recs.error) return <ErrorText>{String(recs.error)}</ErrorText>;
  if (!recs.data) return <p className="p-6 text-center text-sm text-muted">{t("recs.loading")}</p>;
  const r = recs.data;
  const target = [instance.mcVersion, instance.loader === "vanilla" ? null : instance.loader]
    .filter(Boolean)
    .join(" ");

  const sections: { title: string; hint?: string; items: { hit: Hit; note?: string }[] }[] = [
    {
      title: t("recs.missing"),
      hint: t("recs.missing.hint"),
      items: r.missing.map((s) => ({ hit: s.hit, note: t("recs.neededBy", { name: s.because }) })),
    },
    {
      title: t("recs.pairings"),
      items: r.pairings.map((s) => ({ hit: s.hit, note: t("recs.pairsWith", { name: s.because }) })),
    },
    {
      title: t("recs.similar"),
      hint: r.similarCategories
        .map((c) => c.replaceAll("-", " "))
        .join(", ")
        .replace(/^./, (c) => c.toUpperCase()),
      items: r.similar.map((hit) => ({ hit })),
    },
    {
      title: target ? t("recs.popularFor", { target }) : t("recs.popular"),
      items: r.popular.map((hit) => ({ hit })),
    },
    { title: t("recs.updated"), items: r.updated.map((hit) => ({ hit })) },
  ];

  // Each project only in the first section that suggests it.
  const seen = new Set<string>();
  for (const s of sections) {
    s.items = s.items.filter(({ hit }) => !seen.has(hit.id) && seen.add(hit.id));
  }

  return (
    <div className="space-y-6 py-2">
      {sections
        .filter((s) => s.items.length > 0)
        .map((s) => (
          <section key={s.title} aria-label={s.title}>
            <h3 className="px-2 text-sm font-semibold">{s.title}</h3>
            {s.hint && <p className="px-2 text-xs text-muted">{s.hint}</p>}
            <ul>
              {s.items.map(({ hit, note }) => (
                <HitCard
                  key={`${hit.source}:${hit.id}`}
                  hit={hit}
                  note={note}
                  installed={installed.has(projectKey(hit.source, hit.id))}
                  onOpen={() => onOpen(hit)}
                  onInstall={() => onInstall(hit)}
                />
              ))}
            </ul>
          </section>
        ))}
    </div>
  );
}
