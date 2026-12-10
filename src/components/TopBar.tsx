import { t } from "../lib/i18n";
import { useUi, type View } from "../store";

const TABS: View[] = ["library", "browse", "updates", "sync", "history"];

export function TopBar() {
  const view = useUi((s) => s.view);
  const setView = useUi((s) => s.setView);

  return (
    <header className="flex h-14 shrink-0 items-center gap-6 border-b border-line px-6">
      <h1 className="truncate text-sm font-medium text-muted">{t("instances.none")}</h1>
      <nav aria-label="Sections" className="flex gap-1">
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
