import { Download, Heart } from "lucide-react";
import type { Hit, SourceKind } from "../lib/api";
import { compact, t } from "../lib/i18n";
import { Button, InstanceIcon } from "./ui";

/** One project in a result list: opens its page, or installs it in one click. */
export function HitCard({
  hit: h,
  installed,
  note,
  alsoOn = [],
  onOpen,
  onInstall,
}: {
  hit: Hit;
  installed: boolean;
  /** Why it's shown, for recommendations. */
  note?: string;
  alsoOn?: SourceKind[];
  onOpen: () => void;
  onInstall: () => void;
}) {
  return (
    <li className="flex items-start gap-3 border-b border-line px-2 py-3">
      <button type="button" onClick={onOpen} className="flex min-w-0 flex-1 items-start gap-3 text-left">
        <InstanceIcon name={h.title} url={h.iconUrl} size="size-12" />
        <div className="min-w-0">
          <div className="flex items-baseline gap-2">
            <span className="truncate font-medium">{h.title}</span>
            {h.author && (
              <span className="shrink-0 text-xs text-muted">{t("browse.by", { name: h.author })}</span>
            )}
          </div>
          {note && <p className="text-xs text-accent">{note}</p>}
          <p className="line-clamp-2 text-xs text-muted">{h.description}</p>
          <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-muted">
            <span className="flex items-center gap-1">
              <Download className="size-3" aria-hidden />
              {compact.format(h.downloads)}
            </span>
            {h.follows !== null && (
              <span className="flex items-center gap-1">
                <Heart className="size-3" aria-hidden />
                {compact.format(h.follows)}
              </span>
            )}
            <span>{t(`source.${h.source}`)}</span>
            {alsoOn.map((s) => (
              <span key={s}>{t("browse.alsoOn", { source: t(`source.${s}`) })}</span>
            ))}
            {h.clientOnly && (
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
      {installed ? (
        <span className="shrink-0 px-3 py-1.5 text-xs text-muted">{t("browse.installed")}</span>
      ) : (
        <Button className="shrink-0" onClick={onInstall}>
          {t("browse.install")}
        </Button>
      )}
    </li>
  );
}
