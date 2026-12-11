import { t } from "../lib/i18n";
import { describe, useSelectedInstance } from "../hooks/useInstances";
import { useUi, type View } from "../store";
import { Button, InstanceIcon } from "./ui";
import { PlayButton } from "./PlayButton";
import { formatPlaytime } from "../lib/time";

const TABS: View[] = ["library", "worlds", "servers", "updates", "sync", "history", "console", "options"];

export function TopBar() {
  const view = useUi((s) => s.view);
  const section = useUi((s) => s.section);
  const setView = useUi((s) => s.setView);
  const openDialog = useUi((s) => s.openDialog);
  const instance = useSelectedInstance();

  return (
    <header className="flex h-16 shrink-0 items-center gap-6 border-b border-line px-6">
      <div className="flex min-w-0 items-center gap-3">
        {instance ? (
          <>
            <InstanceIcon name={instance.name} url={instance.iconUrl} />
            <div className="min-w-0">
              <h1 className="truncate text-sm font-semibold">{instance.name}</h1>
              <p className="truncate text-xs text-muted">
                {describe(instance)}
                {instance.playtime >= 60 &&
                  ` · ${t("instances.playtime", { time: formatPlaytime(instance.playtime) })}`}
              </p>
            </div>
            <Button className="shrink-0" onClick={() => openDialog("edit")}>
              {t("instances.edit")}
            </Button>
            <PlayButton instance={instance} />
          </>
        ) : (
          <h1 className="text-sm font-medium text-muted">{t("instances.none")}</h1>
        )}
      </div>
      {section === "browse" && instance && (
        <p className="ml-auto text-xs text-muted">{t("browse.into", { name: instance.name })}</p>
      )}
      <nav aria-label="Sections" className={`ml-auto flex gap-1 ${section === "instances" ? "" : "hidden"}`}>
        {TABS.map((tab) => (
          <button
            key={tab}
            type="button"
            onClick={() => setView(tab)}
            aria-current={view === tab ? "page" : undefined}
            className={`rounded-md px-3 py-1.5 text-sm ${
              view === tab ? "bg-raised font-medium text-fg" : "text-muted hover:text-fg"
            }`}
          >
            {t(`nav.${tab}`)}
          </button>
        ))}
      </nav>
    </header>
  );
}
