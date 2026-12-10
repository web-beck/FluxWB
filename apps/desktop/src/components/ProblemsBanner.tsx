import { useQuery } from "@tanstack/react-query";
import { AlertTriangle } from "lucide-react";
import { api, type Instance } from "../lib/api";
import { t } from "../lib/i18n";

/** Duplicates, wrong loader or version, incompatibilities and missing dependencies. */
export function ProblemsBanner({ instance, stamp }: { instance: Instance; stamp: number }) {
  const problems = useQuery({
    // Re-checked whenever the content list changes.
    queryKey: ["problems", instance.id, stamp],
    queryFn: () => api.listProblems(instance.id, crypto.randomUUID()),
    enabled: stamp > 0,
    staleTime: Infinity,
  });
  const list = problems.data ?? [];
  if (list.length === 0) return null;
  return (
    <details className="border-b border-line bg-raised px-6 py-2 text-sm">
      <summary className="flex cursor-pointer items-center gap-2 text-xs font-medium">
        <AlertTriangle className="size-3.5 text-danger" aria-hidden />
        {t("problems.title", { n: list.length })}
      </summary>
      <ul className="mt-2 space-y-1 text-xs">
        {list.map((p, i) => (
          <li key={i} title={p.files.join("\n")}>
            {t(`problems.${p.kind}`, {
              title: p.title,
              detail: p.detail,
              files: p.files.join(", "),
              mc: instance.mcVersion ?? "",
            })}
          </li>
        ))}
      </ul>
    </details>
  );
}
