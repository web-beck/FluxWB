import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, Pencil, Play, RefreshCw, Star, Trash2 } from "lucide-react";
import { api, type Instance, type Server, type ServerEdit } from "../lib/api";
import { t } from "../lib/i18n";
import { motdSpans } from "../lib/motd";
import { useJob } from "../hooks/useContent";
import { useGame } from "../hooks/useGame";
import { useUi } from "../store";
import { Button, ErrorText, IconButton, InstanceIcon, Progress, inputClass } from "../components/ui";

export function ServersView({ instance }: { instance: Instance }) {
  const qc = useQueryClient();
  const key = ["servers", instance.id];
  const servers = useQuery({ queryKey: key, queryFn: () => api.listServers(instance.id) });
  const running = useGame((s) => s.running.has(instance.id));
  const setView = useUi((s) => s.setView);
  const { jobId, progress, run } = useJob();
  const [editing, setEditing] = useState<number | "new" | null>(null);
  const favorites = useQuery({ queryKey: ["favoriteServers"], queryFn: api.listFavoriteServers });
  const starred = (s: Server) =>
    favorites.data?.some((f) => f.instanceId === instance.id && f.address === s.address) ?? false;
  const star = useMutation({
    mutationFn: (s: Server) => api.setFavoriteServer(instance.id, s.name, s.address, !starred(s)),
    onSettled: () => void qc.invalidateQueries({ queryKey: ["favoriteServers"] }),
  });

  const save = useMutation({
    mutationFn: (change: (rows: ServerEdit[]) => ServerEdit[]) =>
      api.saveServers(
        instance.id,
        change((servers.data ?? []).map((s, index) => ({ name: s.name, address: s.address, index }))),
      ),
    onSuccess: () => setEditing(null),
    onSettled: () => void qc.invalidateQueries({ queryKey: key }),
  });
  const join = useMutation({
    mutationFn: (s: Server) =>
      run((id) => api.launchInstance(instance.id, id, { type: "server", address: s.address })),
    onSuccess: () => setView("console"),
  });
  const move = (from: number, to: number) =>
    save.mutate((rows) => {
      const [row] = rows.splice(from, 1);
      rows.splice(to, 0, row);
      return rows;
    });

  const error = servers.error ?? save.error ?? join.error ?? star.error;
  const errorText = error && !String(error).includes("Cancelled") ? String(error) : null;
  const list = servers.data ?? [];

  return (
    <div className="mx-auto max-w-4xl space-y-4 px-6 py-5">
      <div className="flex items-center gap-3">
        <p className="mr-auto text-xs text-muted">{t("servers.hint")}</p>
        <Button onClick={() => void qc.invalidateQueries({ queryKey: ["ping"] })}>
          <RefreshCw className="mr-1.5 inline size-3.5" aria-hidden />
          {t("servers.refresh")}
        </Button>
        <Button variant="primary" onClick={() => setEditing("new")}>
          {t("servers.add")}
        </Button>
      </div>
      {jobId && (
        <Progress
          done={progress?.done ?? 0}
          total={progress?.total ?? 0}
          label={progress?.label ?? ""}
          onCancel={() => void api.cancelJob(jobId)}
        />
      )}
      {errorText && <ErrorText>{errorText}</ErrorText>}
      {editing === "new" && (
        <ServerForm
          onCancel={() => setEditing(null)}
          onSave={(name, address) => save.mutate((rows) => [...rows, { name, address, index: null }])}
        />
      )}
      {list.length === 0 && editing !== "new" && (
        <p className="py-6 text-center text-sm text-muted">{t("servers.empty")}</p>
      )}
      <ul className="space-y-2">
        {list.map((s, i) =>
          editing === i ? (
            <li key={i}>
              <ServerForm
                initial={s}
                onCancel={() => setEditing(null)}
                onSave={(name, address) =>
                  save.mutate((rows) => rows.map((r, j) => (j === i ? { ...r, name, address } : r)))
                }
              />
            </li>
          ) : (
            <li
              key={`${i}-${s.address}`}
              className="flex items-center gap-3 rounded-lg border border-line bg-surface px-4 py-3"
            >
              <ServerRow server={s} />
              <Button variant="primary" disabled={running || !!jobId} onClick={() => join.mutate(s)}>
                <Play className="mr-1.5 inline size-3.5" aria-hidden />
                {t("servers.join")}
              </Button>
              <div className="flex">
                <IconButton
                  label={t(starred(s) ? "servers.unstar" : "servers.star")}
                  aria-pressed={starred(s)}
                  className={starred(s) ? "text-accent" : ""}
                  onClick={() => star.mutate(s)}
                >
                  <Star fill={starred(s) ? "currentColor" : "none"} />
                </IconButton>
                <IconButton label={t("servers.up")} disabled={i === 0} onClick={() => move(i, i - 1)}>
                  <ArrowUp />
                </IconButton>
                <IconButton
                  label={t("servers.down")}
                  disabled={i === list.length - 1}
                  onClick={() => move(i, i + 1)}
                >
                  <ArrowDown />
                </IconButton>
                <IconButton label={t("servers.edit")} onClick={() => setEditing(i)}>
                  <Pencil />
                </IconButton>
                <IconButton
                  label={t("servers.remove")}
                  className="hover:text-danger"
                  onClick={() => save.mutate((rows) => rows.filter((_, j) => j !== i))}
                >
                  <Trash2 />
                </IconButton>
              </div>
            </li>
          ),
        )}
      </ul>
    </div>
  );
}

export function ServerRow({ server }: { server: Server }) {
  const ping = useQuery({
    queryKey: ["ping", server.address],
    queryFn: () => api.pingServer(server.address),
    staleTime: 60_000,
    retry: false,
  });
  const st = ping.data;
  return (
    <>
      <InstanceIcon name={server.name} url={st?.favicon ?? server.icon} size="size-12" />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2">
          <h3 className="truncate text-sm font-medium">{server.name}</h3>
          <span className="truncate text-xs text-muted">{server.address}</span>
        </div>
        {ping.isPending && <p className="text-xs text-muted">{t("servers.pinging")}</p>}
        {ping.error && <p className="text-xs text-danger">{String(ping.error)}</p>}
        {st && (
          <p className="line-clamp-2 rounded bg-black/60 px-1.5 py-0.5 font-mono text-xs whitespace-pre-line text-[#aaaaaa]">
            {motdSpans(st.motd).map((s, i) => (
              <span
                key={i}
                style={{
                  color: s.color,
                  fontWeight: s.bold ? 700 : undefined,
                  fontStyle: s.italic ? "italic" : undefined,
                  textDecoration:
                    [s.underlined && "underline", s.strikethrough && "line-through"]
                      .filter(Boolean)
                      .join(" ") || undefined,
                }}
              >
                {s.text}
              </span>
            ))}
          </p>
        )}
      </div>
      {st && (
        <div className="shrink-0 text-right text-xs text-muted" title={st.sample.join("\n") || undefined}>
          <div>{t("servers.players", { online: st.online ?? "?", max: st.max ?? "?" })}</div>
          <div>
            {st.latencyMs !== null && `${st.latencyMs} ms · `}
            {st.version}
          </div>
        </div>
      )}
    </>
  );
}

function ServerForm({
  initial,
  onSave,
  onCancel,
}: {
  initial?: Server;
  onSave: (name: string, address: string) => void;
  onCancel: () => void;
}) {
  const [name, setName] = useState(initial?.name ?? "");
  const [address, setAddress] = useState(initial?.address ?? "");
  return (
    <form
      className="flex items-end gap-2 rounded-lg border border-line bg-surface px-4 py-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (address.trim()) onSave(name, address);
      }}
    >
      <label className="flex-1 text-xs text-muted">
        {t("servers.name")}
        <input className={`${inputClass} mt-1`} value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <label className="flex-1 text-xs text-muted">
        {t("servers.address")}
        <input
          className={`${inputClass} mt-1`}
          value={address}
          placeholder="play.example.net"
          required
          onChange={(e) => setAddress(e.target.value)}
        />
      </label>
      <Button onClick={onCancel}>{t("action.cancel")}</Button>
      <Button variant="primary" type="submit">
        {t("action.save")}
      </Button>
    </form>
  );
}
