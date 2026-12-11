import { useEffect, useMemo, useRef, useState } from "react";
import type { Instance } from "../lib/api";
import { t } from "../lib/i18n";
import { useGame } from "../hooks/useGame";
import { Button, inputClass } from "../components/ui";

const levelClass = (line: string, stderr: boolean) =>
  stderr || /\/(ERROR|FATAL)\]|\bException\b/.test(line)
    ? "text-danger"
    : /\/WARN\]/.test(line)
      ? "text-accent"
      : "text-fg";

/** The game's live output: search, follow the end, copy. */
export function ConsoleView({ instance }: { instance: Instance }) {
  const lines = useGame((s) => s.logs[instance.id]);
  const crashed = useGame((s) => Boolean(s.crashes[instance.id]));
  const [query, setQuery] = useState("");
  const [follow, setFollow] = useState(true);
  const [copied, setCopied] = useState(false);
  const end = useRef<HTMLDivElement>(null);
  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (lines ?? []).filter((l) => !q || l.line.toLowerCase().includes(q));
  }, [lines, query]);

  useEffect(() => {
    if (follow) end.current?.scrollIntoView({ block: "end" });
  }, [shown, follow]);

  return (
    <div className="flex h-full flex-col">
      {crashed && (
        <div className="flex items-center gap-3 border-b border-line bg-raised px-6 py-2 text-sm">
          <span className="text-danger">{t("crash.banner")}</span>
          <Button className="ml-auto" onClick={() => useGame.setState({ crashOpen: instance.id })}>
            {t("crash.open")}
          </Button>
        </div>
      )}
      <div className="flex items-center gap-3 border-b border-line px-6 py-3">
        <input
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("console.search")}
          aria-label={t("console.search")}
          className={`${inputClass} max-w-72`}
        />
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            className="size-4 accent-accent"
            checked={follow}
            onChange={(e) => setFollow(e.target.checked)}
          />
          {t("console.follow")}
        </label>
        <Button
          className="ml-auto"
          disabled={!lines?.length}
          onClick={() => {
            void navigator.clipboard.writeText((lines ?? []).map((l) => l.line).join("\n"));
            setCopied(true);
          }}
        >
          {t(copied ? "console.copied" : "console.copy")}
        </Button>
      </div>
      <div className="flex-1 overflow-y-auto px-6 py-3 font-mono text-xs leading-relaxed">
        {!lines?.length && <p className="text-muted">{t("console.empty")}</p>}
        {shown.map((l, i) => (
          <div key={i} className={`break-all whitespace-pre-wrap ${levelClass(l.line, l.stderr)}`}>
            {l.line}
          </div>
        ))}
        <div ref={end} />
      </div>
    </div>
  );
}
