import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink, ShieldCheck } from "lucide-react";
import { api, type BatchResult, type GhProject, type GhRelease, type Instance } from "../lib/api";
import { t } from "../lib/i18n";
import { useJobProgress } from "../hooks/useContent";
import { Button, ErrorText, IconButton, InstanceIcon, Progress, inputClass } from "../components/ui";
import { Markdown } from "../components/Markdown";

const mb = (n: number) => `${(n / 1024 / 1024).toFixed(1)} MB`;

/** Install a mod from a GitHub repo's releases and track the repo for updates. */
export function GitHubPanel({ instance }: { instance: Instance }) {
  const qc = useQueryClient();
  const [url, setUrl] = useState("");
  const [pattern, setPattern] = useState("");
  // null pattern = use the one saved for the repo; filled in from the answer.
  const [asked, setAsked] = useState<{ url: string; pattern: string | null } | null>(null);
  const [pre, setPre] = useState(false);
  const [jobId, setJobId] = useState<string | null>(null);
  const [result, setResult] = useState<BatchResult | null>(null);
  const progress = useJobProgress(jobId);

  const project = useQuery({
    queryKey: ["github", instance.id, asked],
    queryFn: async () => {
      const p = await api.githubReleases(instance.id, asked?.url ?? "", asked?.pattern ?? null);
      if (asked?.pattern === null) setPattern(p.pattern ?? "");
      return p;
    },
    enabled: asked !== null,
    staleTime: 5 * 60_000,
    retry: false,
  });

  const install = useMutation({
    mutationFn: async ({ p, versionId }: { p: GhProject; versionId: string }) => {
      const id = crypto.randomUUID();
      setJobId(id);
      setResult(null);
      try {
        // The pattern used now is the one updates will use.
        await api.setGithubPattern(instance.id, p.repo, pattern);
        return await api.installVersions(instance.id, id, [
          { source: "github", projectId: p.repo, versionId },
        ]);
      } finally {
        setJobId(null);
      }
    },
    onSuccess: (res) => {
      setResult(res);
      void qc.invalidateQueries({ queryKey: ["content", instance.id] });
      void qc.invalidateQueries({ queryKey: ["snapshots", instance.id] });
    },
  });

  const p = project.data;
  const releases = p?.releases.filter((r) => pre || !r.prerelease) ?? [];

  return (
    <div className="flex-1 overflow-y-auto px-6 py-4">
      <form
        className="flex flex-wrap items-end gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          if (!url.trim()) return;
          // A new repo starts from its saved pattern; the same repo re-picks with the typed one.
          const same = asked?.url === url.trim();
          setAsked({ url: url.trim(), pattern: same ? pattern : null });
        }}
      >
        <label className="min-w-64 flex-[2] text-xs text-muted">
          {t("github.url")}
          <input
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="https://github.com/owner/repo"
            className={`${inputClass} mt-1`}
          />
        </label>
        <label className="min-w-40 flex-1 text-xs text-muted">
          {t("github.pattern")}
          <input
            value={pattern}
            onChange={(e) => setPattern(e.target.value)}
            placeholder={t("github.pattern.placeholder")}
            className={`${inputClass} mt-1 font-mono`}
          />
        </label>
        <Button variant="primary" type="submit" disabled={project.isFetching}>
          {t("github.load")}
        </Button>
      </form>
      <p className="mt-2 text-xs text-muted">{t("github.hint")}</p>

      {project.isFetching && <p className="mt-4 text-sm text-muted">{t("github.loading")}</p>}
      {(project.error ?? install.error) && (
        <div className="mt-4">
          <ErrorText>{String(project.error ?? install.error)}</ErrorText>
        </div>
      )}
      {progress && (
        <div className="mt-4">
          <Progress done={progress.done} total={progress.total} label={progress.label} />
        </div>
      )}
      {result && (
        <p role="status" className="mt-4 rounded-md bg-raised px-3 py-2 text-sm">
          {result.failed.length === 0
            ? t("github.installed")
            : result.failed.map((f) => `${f.fileName}: ${f.error}`).join("\n")}
        </p>
      )}

      {p && (
        <section className="mt-5">
          <div className="flex items-center gap-3">
            <InstanceIcon name={p.name} url={p.avatar} />
            <div className="min-w-0">
              <h2 className="truncate font-semibold">{p.name}</h2>
              <p className="text-xs text-muted">{p.owner}</p>
            </div>
            <label className="ml-auto flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                className="size-4 accent-accent"
                checked={pre}
                onChange={(e) => setPre(e.target.checked)}
              />
              {t("github.prereleases")}
            </label>
            <IconButton label={t("library.website")} onClick={() => void openUrl(p.url)}>
              <ExternalLink />
            </IconButton>
          </div>
          {releases.length === 0 && <p className="mt-4 text-sm text-muted">{t("github.noReleases")}</p>}
          <ul className="mt-3 space-y-3">
            {releases.map((r) => (
              <ReleaseCard
                key={`${r.tag}:${r.picked}`}
                release={r}
                busy={install.isPending}
                onInstall={(versionId) => install.mutate({ p, versionId })}
              />
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

function ReleaseCard({
  release: r,
  busy,
  onInstall,
}: {
  release: GhRelease;
  busy: boolean;
  onInstall: (versionId: string) => void;
}) {
  const [chosen, setChosen] = useState(r.picked);
  return (
    <li className="rounded-lg border border-line p-3">
      <div className="flex items-center gap-2">
        <span className="font-medium">{r.name || r.tag}</span>
        {r.prerelease && (
          <span className="rounded bg-raised px-1.5 py-0.5 text-[10px] text-muted">
            {t("github.prerelease")}
          </span>
        )}
        <span className="text-xs text-muted">
          {r.tag} · {r.publishedAt && new Date(r.publishedAt).toLocaleDateString()}
        </span>
        <Button
          variant="primary"
          className="ml-auto"
          disabled={!chosen || busy}
          onClick={() => chosen && onInstall(chosen)}
        >
          {t("browse.install")}
        </Button>
      </div>
      {r.assets.length === 0 ? (
        <p className="mt-2 text-xs text-muted">{t("github.noJars")}</p>
      ) : (
        <fieldset className="mt-2 space-y-1">
          <legend className="sr-only">{t("github.asset")}</legend>
          {r.assets.map((a) => (
            <label key={a.versionId} className="flex items-center gap-2 text-sm">
              <input
                type="radio"
                name={`asset-${r.tag}`}
                className="accent-accent"
                checked={chosen === a.versionId}
                onChange={() => setChosen(a.versionId)}
              />
              <span className="truncate font-mono text-xs">{a.name}</span>
              <span className="text-xs text-muted">{mb(a.size)}</span>
              {a.versionId === r.picked && (
                <span className="text-xs text-accent">{t("github.autoPicked")}</span>
              )}
              {a.verified && (
                <ShieldCheck className="size-3.5 text-muted" aria-label={t("github.verified")} />
              )}
            </label>
          ))}
        </fieldset>
      )}
      {r.body && (
        <details className="mt-2">
          <summary className="cursor-pointer text-xs text-muted">{t("github.notes")}</summary>
          <Markdown source={r.body} className="mt-2" />
        </details>
      )}
    </li>
  );
}
