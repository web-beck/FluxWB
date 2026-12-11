import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ask } from "../components/ConfirmDialog";
import { api, type Instance, type Snapshot } from "../lib/api";
import { t } from "../lib/i18n";
import { Button, ErrorText } from "../components/ui";

export function HistoryView({ instance }: { instance: Instance }) {
  const qc = useQueryClient();
  const key = ["snapshots", instance.id];
  const query = useQuery({ queryKey: key, queryFn: () => api.listSnapshots(instance.id) });

  const rollback = useMutation({
    mutationFn: async ({ s, index }: { s: Snapshot; index: number | null }) => {
      const names =
        index === null
          ? s.entries.filter((e) => !e.rolledBack).map((e) => e.title)
          : [s.entries[index].title];
      const ok = await ask(t("history.rollback.confirm", { list: names.join("\n") }), { kind: "warning" });
      if (ok) await api.rollbackSnapshot(s.id, index);
    },
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: key });
      void qc.invalidateQueries({ queryKey: ["content", instance.id] });
      // Update checks only run on request, so drop the stale result rather than refetch.
      void qc.resetQueries({ queryKey: ["updates", instance.id] });
    },
  });

  const remove = useMutation({
    mutationFn: async (s: Snapshot) => {
      if (await ask(t("history.delete.confirm"), { kind: "warning" })) await api.deleteSnapshot(s.id);
    },
    onSettled: () => void qc.invalidateQueries({ queryKey: key }),
  });

  const error = query.error ?? rollback.error ?? remove.error;

  return (
    <div className="mx-auto max-w-3xl space-y-4 px-6 py-5">
      <p className="text-xs text-muted">{t("history.hint")}</p>
      {error && <ErrorText>{String(error)}</ErrorText>}
      {query.data?.length === 0 && (
        <p className="py-6 text-center text-sm text-muted">{t("history.empty")}</p>
      )}
      {query.data?.map((s) => {
        const pending = s.entries.filter((e) => !e.rolledBack).length;
        return (
          <section key={s.id} className="rounded-lg border border-line bg-surface">
            <header className="flex items-center gap-2 border-b border-line px-4 py-2.5">
              <div className="mr-auto">
                <h3 className="text-sm font-medium">
                  {t(`history.label.${s.label}`, { n: s.entries.length })}
                </h3>
                <p className="text-xs text-muted">{new Date(s.createdAt * 1000).toLocaleString()}</p>
              </div>
              <Button
                disabled={pending === 0 || rollback.isPending}
                onClick={() => rollback.mutate({ s, index: null })}
              >
                {t("history.rollbackAll")}
              </Button>
              <Button variant="danger" disabled={remove.isPending} onClick={() => remove.mutate(s)}>
                {t("history.delete")}
              </Button>
            </header>
            <ul>
              {s.entries.map((e, index) => (
                <li
                  key={index}
                  className="flex items-center gap-3 border-b border-line px-4 py-2 text-sm last:border-b-0"
                >
                  <div className={`min-w-0 flex-1 ${e.rolledBack ? "opacity-55" : ""}`}>
                    <div className="truncate">{e.title}</div>
                    <div className="truncate text-xs text-muted">
                      {e.fromVersion ?? "—"} → {e.toVersion ?? "—"}
                    </div>
                  </div>
                  {e.rolledBack ? (
                    <span className="text-xs text-muted">{t("history.rolledBack")}</span>
                  ) : (
                    <Button disabled={rollback.isPending} onClick={() => rollback.mutate({ s, index })}>
                      {t("history.rollback")}
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}
