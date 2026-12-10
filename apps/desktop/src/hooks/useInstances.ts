import { useQuery } from "@tanstack/react-query";
import { api, type InstanceMeta } from "../lib/api";
import { t } from "../lib/i18n";
import { useUi } from "../store";

export function useInstances() {
  return useQuery({ queryKey: ["instances"], queryFn: api.listInstances });
}

export function useSelectedInstance() {
  const id = useUi((s) => s.selectedInstanceId);
  return useInstances().data?.find((i) => i.id === id) ?? null;
}

/** "26.4 · Fabric 0.20.1", or a hint when nothing is known. */
export function describe(m: Pick<InstanceMeta, "mcVersion" | "loader" | "loaderVersion">): string {
  const loader =
    m.loader &&
    [t(`loader.${m.loader}`), m.loader !== "vanilla" && m.loaderVersion].filter(Boolean).join(" ");
  return [m.mcVersion, loader].filter(Boolean).join(" · ") || t("instances.unknownVersion");
}
