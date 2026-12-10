import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../lib/api";
import { t } from "../lib/i18n";
import { Button, ErrorText } from "../components/ui";

/** What the app did recently, and a button that copies a bug-report summary. */
export function LogsView() {
  const [errorsOnly, setErrorsOnly] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const logs = useQuery({ queryKey: ["logs"], queryFn: api.getLogs, refetchInterval: 2000 });
  const lines = (logs.data ?? []).filter((l) => !errorsOnly || l.level === "error").reverse();

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(await api.debugInfo());
      setCopied(t("logs.copied"));
    } catch (e) {
      setCopied(String(e));
    }
  };

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-3 border-b border-line px-6 py-3">
        <h2 className="mr-auto text-base font-semibold">{t("nav.logs")}</h2>
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            className="size-4 accent-accent"
            checked={errorsOnly}
            onChange={(e) => setErrorsOnly(e.target.checked)}
          />
          {t("logs.errorsOnly")}
        </label>
        <Button variant="primary" onClick={() => void copy()}>
          {t("logs.copy")}
        </Button>
      </div>
      {copied && (
        <p role="status" className="border-b border-line px-6 py-2 text-xs text-muted">
          {copied}
        </p>
      )}
      {logs.error && <ErrorText>{String(logs.error)}</ErrorText>}
      <ol className="flex-1 overflow-y-auto px-6 py-2 font-mono text-xs">
        {lines.length === 0 && <li className="py-6 text-center text-muted">{t("logs.empty")}</li>}
        {lines.map((l, i) => (
          <li key={`${l.at}-${i}`} className="flex gap-3 border-b border-line/50 py-1">
            <time className="shrink-0 text-muted">{new Date(l.at).toLocaleTimeString()}</time>
            <span className={`w-10 shrink-0 ${l.level === "error" ? "text-danger" : "text-muted"}`}>
              {l.level}
            </span>
            <span className="break-all">{l.message}</span>
          </li>
        ))}
      </ol>
    </div>
  );
}
