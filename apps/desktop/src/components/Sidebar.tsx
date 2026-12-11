import { t } from "../lib/i18n";
import { describe, useInstances } from "../hooks/useInstances";
import { usePendingCount } from "../hooks/useUpdates";
import { useUi } from "../store";
import { formatPlaytime } from "../lib/time";
import { Button, ErrorText, InstanceIcon, inputClass } from "./ui";

export function Sidebar() {
  const query = useUi((s) => s.instanceQuery);
  const setQuery = useUi((s) => s.setInstanceQuery);
  const openDialog = useUi((s) => s.openDialog);

  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-line bg-surface">
      <div className="space-y-2 px-3 pt-4">
        <input
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("instances.search")}
          aria-label={t("instances.search")}
          className={inputClass}
        />
        <Button variant="primary" className="w-full" onClick={() => openDialog("create")}>
          {t("instances.new")}
        </Button>
        <div className="grid grid-cols-2 gap-2">
          <Button onClick={() => openDialog("add")}>{t("instances.add")}</Button>
          <Button onClick={() => openDialog("scan")}>{t("instances.scan")}</Button>
        </div>
      </div>

      <InstanceList />
      <TotalPlaytime />
    </aside>
  );
}

function TotalPlaytime() {
  const total = useInstances().data?.reduce((sum, i) => sum + i.playtime, 0) ?? 0;
  if (total < 60) return null;
  return (
    <p className="border-t border-line px-4 py-2 text-xs text-muted">
      {t("instances.totalPlaytime", { time: formatPlaytime(total) })}
    </p>
  );
}

function InstanceList() {
  const { data, error } = useInstances();
  const query = useUi((s) => s.instanceQuery.trim().toLowerCase());
  const selectedId = useUi((s) => s.selectedInstanceId);
  const select = useUi((s) => s.selectInstance);
  const section = useUi((s) => s.section);
  const setSection = useUi((s) => s.setSection);

  const shown = data?.filter((i) => i.name.toLowerCase().includes(query)) ?? [];

  return (
    <nav aria-label="Instances" className="flex-1 overflow-y-auto px-2 py-3">
      {error && <ErrorText>{String(error)}</ErrorText>}
      {data && shown.length === 0 && (
        <p className="px-2 text-xs text-muted">{t(data.length ? "instances.noMatch" : "instances.empty")}</p>
      )}
      <ul className="space-y-0.5">
        {shown.map((i) => {
          const active = i.id === selectedId;
          return (
            <li key={i.id}>
              <button
                type="button"
                onClick={() => {
                  select(i.id);
                  // Browse keeps installing into the picked instance; elsewhere, show it.
                  if (section !== "browse") setSection("instances");
                }}
                aria-current={active ? "true" : undefined}
                title={i.path}
                className={`flex w-full items-center gap-2.5 rounded-lg px-2 py-1.5 text-left ${
                  active ? "bg-raised" : "hover:bg-raised/60"
                }`}
              >
                <InstanceIcon name={i.name} url={i.iconUrl} />
                <span className="min-w-0 flex-1">
                  <span className={`block truncate text-sm ${active ? "font-medium" : ""}`}>{i.name}</span>
                  <span className={`block truncate text-xs ${i.missing ? "text-danger" : "text-muted"}`}>
                    {i.missing ? t("instances.missing") : describe({ ...i, loaderVersion: null })}
                    {!i.missing && i.launcher !== "fluxwb" && i.launcher !== "manual" && (
                      <span className="ml-1 rounded bg-raised px-1 text-[10px]">
                        {t(`launcher.${i.launcher}`)}
                      </span>
                    )}
                  </span>
                </span>
                <UpdateBadge instanceId={i.id} />
              </button>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}

function UpdateBadge({ instanceId }: { instanceId: number }) {
  const n = usePendingCount(instanceId);
  if (!n) return null;
  return (
    <span
      title={t("instances.updates", { n })}
      className="shrink-0 rounded-full bg-accent px-1.5 text-[10px] font-semibold text-accent-fg"
    >
      {n}
    </span>
  );
}
