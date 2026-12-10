import { t, type MessageKey } from "../lib/i18n";
import { useUi, type View } from "../store";

export function Sidebar() {
  const query = useUi((s) => s.instanceQuery);
  const setQuery = useUi((s) => s.setInstanceQuery);

  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-line bg-surface">
      <div className="flex items-center gap-2.5 px-4 pt-4 pb-3">
        <img src="/logo.svg" alt="" className="size-7" />
        <span className="text-[15px] font-semibold tracking-tight">{t("app.name")}</span>
      </div>

      <div className="px-3">
        <input
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("instances.search")}
          aria-label={t("instances.search")}
          className="w-full rounded-md border border-line bg-bg px-3 py-1.5 text-sm placeholder:text-muted"
        />
      </div>

      <nav aria-label="Instances" className="flex-1 overflow-y-auto px-3 py-3">
        <p className="px-1 text-xs leading-relaxed text-muted">{t("instances.empty")}</p>
      </nav>

      <div className="border-t border-line p-2">
        <NavButton view="settings" label="nav.settings" />
        <NavButton view="logs" label="nav.logs" />
      </div>
    </aside>
  );
}

function NavButton({ view, label }: { view: View; label: MessageKey }) {
  const active = useUi((s) => s.view === view);
  const setView = useUi((s) => s.setView);
  return (
    <button
      type="button"
      onClick={() => setView(view)}
      aria-current={active ? "page" : undefined}
      className={`block w-full rounded-md px-3 py-1.5 text-left text-sm ${
        active ? "bg-raised text-fg" : "text-muted hover:bg-raised hover:text-fg"
      }`}
    >
      {t(label)}
    </button>
  );
}
