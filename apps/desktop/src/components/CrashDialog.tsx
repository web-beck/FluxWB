import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, type CrashFix, type InstallRoot } from "../lib/api";
import { t } from "../lib/i18n";
import { useGame } from "../hooks/useGame";
import { useInstances } from "../hooks/useInstances";
import { useUi } from "../store";
import { Modal } from "./Modal";
import { InstallDialog } from "./InstallDialog";
import { Button, ErrorText } from "./ui";

/** Opens after a crash: what the crash report and log point at, with one-click fixes. */
export function CrashDialog() {
  const id = useGame((s) => s.crashOpen);
  const crash = useGame((s) => (s.crashOpen === null ? undefined : s.crashes[s.crashOpen]));
  const instance = useInstances().data?.find((i) => i.id === id);
  const selectInstance = useUi((s) => s.selectInstance);
  const setView = useUi((s) => s.setView);
  const [done, setDone] = useState<Set<number>>(new Set());
  const [installing, setInstalling] = useState<InstallRoot[] | null>(null);
  const close = () => {
    useGame.setState({ crashOpen: null });
    setDone(new Set());
  };

  const apply = useMutation({
    mutationFn: async ({ fix, index }: { fix: CrashFix; index: number }) => {
      if (id === null) return;
      if (fix.type === "installMod") {
        // The install plan matches Modrinth projects by id, so look the slug up first.
        const hits = await api.getProjects("modrinth", [fix.slug]);
        if (!hits.length) throw new Error(t("crash.fix.notFound", { slug: fix.slug }));
        setInstalling(hits.map((h) => ({ source: "modrinth", projectId: h.id, versionId: null })));
      } else {
        const options = await api.instanceOptions(id);
        await api.saveInstanceOptions(
          id,
          fix.type === "setMemory" ? { ...options, maxMemoryMb: fix.mb } : { ...options, javaPath: null },
        );
        // Installs finish in their own dialog; settings changes are done now.
        setDone((d) => new Set(d).add(index));
      }
    },
  });

  if (!crash || !instance) return null;
  return (
    <>
      <Modal open={installing === null} onClose={close} title={t("crash.title", { name: instance.name })}>
        <div className="space-y-4 text-sm">
          <p className="rounded-md bg-raised px-3 py-2 font-mono text-xs break-words">{crash.summary}</p>
          {crash.findings.length === 0 ? (
            <p className="text-muted">{t("crash.unknown")}</p>
          ) : (
            <ul className="space-y-3">
              {crash.findings.map((f, i) => (
                <li key={f.title} className="space-y-1 rounded-md border border-line p-3">
                  <div className="font-medium">{f.title}</div>
                  <p className="text-xs text-muted">{f.detail}</p>
                  {f.fix &&
                    (done.has(i) ? (
                      <p className="text-xs text-accent">{t("crash.fix.done")}</p>
                    ) : (
                      <Button
                        variant="primary"
                        disabled={apply.isPending}
                        onClick={() => apply.mutate({ fix: f.fix as CrashFix, index: i })}
                      >
                        {f.fix.type === "installMod"
                          ? t("crash.fix.install", { slug: f.fix.slug })
                          : f.fix.type === "setMemory"
                            ? t("crash.fix.memory", { mb: f.fix.mb })
                            : t("crash.fix.java")}
                      </Button>
                    ))}
                </li>
              ))}
            </ul>
          )}
          {apply.error && <ErrorText>{String(apply.error)}</ErrorText>}
          <div className="flex flex-wrap justify-end gap-2">
            {crash.report && (
              <Button onClick={() => void revealItemInDir(crash.report as string)}>
                {t("crash.report")}
              </Button>
            )}
            <Button
              onClick={() => {
                selectInstance(instance.id);
                setView("console");
                close();
              }}
            >
              {t("crash.console")}
            </Button>
            <Button variant="primary" onClick={close}>
              {t("action.close")}
            </Button>
          </div>
        </div>
      </Modal>
      <InstallDialog instance={instance} roots={installing} onClose={() => setInstalling(null)} />
    </>
  );
}
