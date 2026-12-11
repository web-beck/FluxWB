import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type Instance, type LaunchOptions } from "../lib/api";
import { t } from "../lib/i18n";
import { useSettings } from "../hooks/useSettings";
import { formatPlaytime, ago } from "../lib/time";
import { BUILT_IN, EMPTY, LaunchOptionsForm, over } from "../components/LaunchOptionsForm";
import { Button, ErrorText } from "../components/ui";

/** One instance's launch options over the global defaults, and its playtime. */
export function InstanceSettingsView({ instance }: { instance: Instance }) {
  const qc = useQueryClient();
  const settings = useSettings().data;
  const key = ["instanceOptions", instance.id];
  const options = useQuery({ queryKey: key, queryFn: () => api.instanceOptions(instance.id) });
  const save = useMutation({
    mutationFn: (o: LaunchOptions) => api.saveInstanceOptions(instance.id, o),
    onSuccess: (o) => qc.setQueryData(key, o),
  });
  if (options.error) return <ErrorText>{String(options.error)}</ErrorText>;
  if (!options.data || !settings) return null;
  const custom = JSON.stringify(options.data) !== JSON.stringify(EMPTY);

  return (
    <div className="mx-auto max-w-2xl space-y-6 px-6 py-8">
      <header className="space-y-1">
        <h2 className="text-lg font-semibold">{t("launch.instance.title")}</h2>
        <p className="text-xs text-muted">{t("launch.instance.hint")}</p>
        <p className="text-sm">
          {instance.lastPlayed
            ? t("launch.played", { time: formatPlaytime(instance.playtime), when: ago(instance.lastPlayed) })
            : t("launch.neverPlayed")}
        </p>
      </header>
      <LaunchOptionsForm
        key={JSON.stringify(options.data)}
        value={options.data}
        inherited={over(settings.launch, BUILT_IN)}
        onSave={(o) => save.mutate(o)}
        saving={save.isPending}
        error={save.error}
      />
      {custom && (
        <Button onClick={() => save.mutate(EMPTY)} disabled={save.isPending}>
          {t("launch.resetAll")}
        </Button>
      )}
    </div>
  );
}
