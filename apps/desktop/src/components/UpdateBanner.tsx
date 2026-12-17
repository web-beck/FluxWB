import { useState } from "react";
import { t } from "../lib/i18n";
import { installUpdate, useAppUpdate } from "../hooks/useAppUpdate";
import { useGame } from "../hooks/useGame";
import { Markdown } from "./Markdown";
import { Button } from "./ui";

/** Shown once a new FluxWB version has downloaded: what's new, and a restart to install it. */
export function UpdateBanner() {
  const { status, update } = useAppUpdate();
  const playing = useGame((s) => s.running.size > 0);
  const [notes, setNotes] = useState(false);
  const [hidden, setHidden] = useState(false);
  if (status !== "ready" || !update || hidden) return null;
  return (
    <div role="status" className="border-b border-line bg-surface px-5 py-2.5 text-sm">
      <div className="flex items-center gap-3">
        <span className="mr-auto">{t("appUpdate.ready", { version: update.version })}</span>
        {update.body && <Button onClick={() => setNotes(!notes)}>{t("appUpdate.notes")}</Button>}
        <Button onClick={() => setHidden(true)}>{t("appUpdate.later")}</Button>
        <Button
          variant="primary"
          disabled={playing}
          title={playing ? t("appUpdate.closeGame") : undefined}
          onClick={() => void installUpdate()}
        >
          {t("appUpdate.restart")}
        </Button>
      </div>
      {notes && update.body && <Markdown source={update.body} className="mt-2 max-h-60 overflow-y-auto" />}
    </div>
  );
}
