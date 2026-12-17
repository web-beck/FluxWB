import { useEffect, useRef, useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Play, Send, X } from "lucide-react";
import {
  api,
  type Friend,
  type Message,
  type Privacy,
  type SearchHit,
  type Social,
  type SocialPerson,
} from "../lib/api";
import { t, type MessageKey } from "../lib/i18n";
import { useJob } from "../hooks/useContent";
import { useInstances } from "../hooks/useInstances";
import { useUi } from "../store";
import { ask } from "../components/ConfirmDialog";
import { Modal } from "../components/Modal";
import { Button, ErrorText, IconButton, Progress, Switch, inputClass } from "../components/ui";

const call = api.cloudApi;
const rel = (id: string) => `/${encodeURIComponent(id)}`;
const display = (p: SocialPerson) => p.username ?? p.minecraftName ?? t("friends.player");

/** The server's error codes, in words; anything else is shown as it came. */
function errorText(e: unknown): string | null {
  if (!e) return null;
  const code = String(e).match(/"error":"(\w+)"/)?.[1] ?? "";
  return CODES.includes(code) ? t(`friends.error.${code}` as MessageKey) : String(e);
}
const CODES = ["invalid_username", "username_taken", "not_accepting", "not_friends", "not_found"];

function activity(f: Friend): string {
  const p = f.presence;
  if (p.status === "offline")
    return p.lastSeen ? t("friends.lastSeen", { when: ago(p.lastSeen) }) : t("friends.offline");
  if (p.status === "online") return t("friends.inLauncher");
  const game = [p.instance, p.mcVersion && `Minecraft ${p.mcVersion}`, p.loader].filter(Boolean).join(" · ");
  return p.server ? t("friends.playingOn", { game, server: p.server }) : t("friends.playing", { game });
}

function ago(iso: string): string {
  const s = (Date.now() - new Date(iso).getTime()) / 1000;
  const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
  for (const [unit, n] of [
    ["day", 86400],
    ["hour", 3600],
    ["minute", 60],
  ] as const) {
    if (s >= n) return rtf.format(-Math.round(s / n), unit);
  }
  return t("friends.justNow");
}

function Avatar({ p, status }: { p: SocialPerson; status?: Friend["presence"]["status"] }) {
  const dot = { online: "bg-emerald-500", in_game: "bg-accent", offline: "bg-line" };
  return (
    <span className="relative grid size-9 shrink-0 place-items-center rounded-lg bg-raised text-sm font-semibold text-muted">
      <span aria-hidden>{display(p).charAt(0).toUpperCase()}</span>
      {status && (
        <span
          className={`absolute -right-0.5 -bottom-0.5 size-3 rounded-full border-2 border-surface ${dot[status]}`}
        />
      )}
    </span>
  );
}

export function FriendsView() {
  const account = useQuery({ queryKey: ["cloudAccount"], queryFn: api.cloudAccount });
  const setSection = useUi((s) => s.setSection);
  if (account.isPending) return null;
  if (!account.data)
    return (
      <div className="grid h-full place-items-center p-8">
        <div className="max-w-md text-center">
          <h2 className="text-lg font-semibold">{t("nav.friends")}</h2>
          <p className="mt-2 text-sm text-muted">{t("friends.signedOut")}</p>
          <Button variant="primary" className="mt-4" onClick={() => setSection("settings")}>
            {t("friends.goSignIn")}
          </Button>
        </div>
      </div>
    );
  return <SocialPanel key={account.data.id} accountId={account.data.id} />;
}

function SocialPanel({ accountId }: { accountId: string }) {
  const qc = useQueryClient();
  const social = useQuery({
    queryKey: ["social", accountId],
    queryFn: () => call<Social>("GET", "/social"),
    // Presence changes as friends play; the app reports every 30 s.
    refetchInterval: 20_000,
  });
  const [chatId, setChatId] = useState<string | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: ["social"] });
  const act = useMutation({
    mutationFn: (f: () => Promise<unknown>) => f(),
    onMutate: () => setError(null),
    onError: setError,
    onSettled: refresh,
  });
  const s = social.data;
  const chatWith = s?.friends.find((f) => f.id === chatId) ?? null;

  if (!s)
    return (
      <p className="p-8 text-center text-sm text-muted">{errorText(social.error) ?? t("cloud.loading")}</p>
    );
  return (
    <div className="grid h-full grid-cols-[20rem_minmax(0,1fr)]">
      <aside className="flex min-h-0 flex-col border-r border-line">
        <Search onAdded={refresh} />
        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-3">
          {s.incoming.length > 0 && (
            <section>
              <h3 className="px-1 pb-1 text-xs font-medium text-muted">{t("friends.requests")}</h3>
              <ul>
                {s.incoming.map((p) => (
                  <li key={p.id} className="flex items-center gap-2 rounded-md p-1.5">
                    <Avatar p={p} />
                    <span className="min-w-0 flex-1 truncate text-sm font-medium">{display(p)}</span>
                    <Button
                      variant="primary"
                      onClick={() => act.mutate(() => call("POST", `/friends${rel(p.id)}`))}
                    >
                      {t("friends.accept")}
                    </Button>
                    <IconButton
                      label={t("friends.decline")}
                      onClick={() => act.mutate(() => call("DELETE", `/friends${rel(p.id)}`))}
                    >
                      <X />
                    </IconButton>
                  </li>
                ))}
              </ul>
            </section>
          )}
          <section>
            <h3 className="px-1 pb-1 text-xs font-medium text-muted">{t("friends.title")}</h3>
            {s.friends.length === 0 && <p className="px-1 py-2 text-sm text-muted">{t("friends.none")}</p>}
            <ul>
              {s.friends.map((f) => (
                <li key={f.id}>
                  <button
                    type="button"
                    onClick={() => setChatId(f.id === chatId ? null : f.id)}
                    aria-current={f.id === chatId}
                    className="flex w-full items-center gap-2.5 rounded-md p-1.5 text-left hover:bg-raised aria-[current=true]:bg-raised"
                  >
                    <Avatar p={f} status={f.presence.status} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm font-medium">{display(f)}</span>
                      <span className="block truncate text-xs text-muted">{activity(f)}</span>
                    </span>
                    {f.unread > 0 && (
                      <span className="rounded-full bg-accent px-1.5 text-xs font-medium text-accent-fg">
                        {f.unread}
                      </span>
                    )}
                  </button>
                </li>
              ))}
            </ul>
          </section>
        </div>
      </aside>
      <main className="min-h-0 min-w-0 overflow-y-auto">
        {chatWith ? (
          <Chat
            accountId={accountId}
            key={chatWith.id}
            friend={chatWith}
            onClose={() => setChatId(null)}
            onRemove={async () => {
              if (!(await ask(t("friends.remove.confirm", { name: display(chatWith) }), { kind: "warning" })))
                return;
              act.mutate(() => call("DELETE", `/friends${rel(chatWith.id)}`), {
                onSuccess: () => setChatId(null),
              });
            }}
            onReported={(blocked) => {
              setNotice(t(blocked ? "friends.report.doneBlocked" : "friends.report.done"));
              if (blocked) setChatId(null);
              void refresh();
            }}
            onBlock={async () => {
              if (!(await ask(t("friends.block.confirm", { name: display(chatWith) }), { kind: "warning" })))
                return;
              act.mutate(() => call("POST", `/blocks${rel(chatWith.id)}`), {
                onSuccess: () => setChatId(null),
              });
            }}
          />
        ) : (
          <Settings social={s} act={(f) => act.mutate(f)} />
        )}
        {notice && (
          <p role="status" className="mx-auto max-w-2xl px-6 pb-4 text-xs text-muted">
            {notice}
          </p>
        )}
        {errorText(error) && (
          <div className="mx-auto max-w-2xl px-6 pb-4">
            <ErrorText>{errorText(error)}</ErrorText>
          </div>
        )}
      </main>
    </div>
  );
}

function Search({ onAdded }: { onAdded: () => void }) {
  const [q, setQ] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const search = useMutation({
    mutationFn: (query: string) => call<SearchHit[]>("GET", `/users/search?q=${encodeURIComponent(query)}`),
  });
  const add = useMutation({
    mutationFn: (p: SearchHit) => call<{ status: string }>("POST", `/friends${rel(p.id)}`),
    onSuccess: (r, p) => {
      setNote(
        t(r?.status === "accepted" ? "friends.nowFriends" : "friends.requestSent", { name: display(p) }),
      );
      search.reset();
      setQ("");
      onAdded();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setNote(null);
    if (q.trim().length >= 3) search.mutate(q.trim());
  };
  return (
    <div className="space-y-2 border-b border-line p-3">
      <form onSubmit={submit}>
        <input
          className={inputClass}
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder={t("friends.search")}
          aria-label={t("friends.searchHint")}
          title={t("friends.searchHint")}
          maxLength={20}
        />
      </form>
      {note && <p className="text-xs text-muted">{note}</p>}
      {search.data && search.data.length === 0 && <p className="text-xs text-muted">{t("friends.nobody")}</p>}
      {search.data && search.data.length > 0 && (
        <ul>
          {search.data.map((p) => (
            <li key={p.id} className="flex items-center gap-2 rounded-md p-1.5">
              <Avatar p={p} />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">{display(p)}</span>
                {p.minecraftName && p.username && (
                  <span className="block truncate text-xs text-muted">Minecraft: {p.minecraftName}</span>
                )}
              </span>
              {p.friends ? (
                <span className="text-xs text-muted">{t("friends.alreadyFriends")}</span>
              ) : p.outgoing ? (
                <span className="text-xs text-muted">{t("friends.requested")}</span>
              ) : (
                <Button variant="primary" disabled={add.isPending} onClick={() => add.mutate(p)}>
                  {t(p.incoming ? "friends.accept" : "friends.add")}
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      {errorText(search.error ?? add.error) && <ErrorText>{errorText(search.error ?? add.error)}</ErrorText>}
    </div>
  );
}

function Chat({
  accountId,
  friend,
  onClose,
  onRemove,
  onBlock,
  onReported,
}: {
  accountId: string;
  friend: Friend;
  onClose: () => void;
  onRemove: () => void;
  onBlock: () => void;
  onReported: (blocked: boolean) => void;
}) {
  const qc = useQueryClient();
  const key = ["social", accountId, "messages", friend.id];
  const messages = useQuery({
    queryKey: key,
    queryFn: () => call<Message[]>("GET", `/messages${rel(friend.id)}`),
    refetchInterval: 5_000,
  });
  const [text, setText] = useState("");
  const [reporting, setReporting] = useState<Message | null>(null);
  const send = useMutation({
    mutationFn: (body: string) => call<Message>("POST", `/messages${rel(friend.id)}`, { body }),
    onSuccess: () => setText(""),
    onSettled: () => void qc.invalidateQueries({ queryKey: key }),
  });
  const log = useRef<HTMLOListElement>(null);
  const count = messages.data?.length ?? 0;
  useEffect(() => {
    log.current?.scrollTo({ top: log.current.scrollHeight });
    // Reading marks them read, so the unread badge goes.
    if (count) void qc.invalidateQueries({ queryKey: ["social", accountId], exact: true });
  }, [count, qc, accountId]);
  const join = useJoin();

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center gap-3 border-b border-line px-5 py-3">
        <Avatar p={friend} status={friend.presence.status} />
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-semibold">{display(friend)}</div>
          <div className="truncate text-xs text-muted">{activity(friend)}</div>
        </div>
        {friend.presence.status === "in_game" && friend.presence.server && (
          <Button variant="primary" disabled={join.busy} onClick={() => void join.start(friend)}>
            <Play className="mr-1.5 inline size-3.5" aria-hidden />
            {t("friends.join")}
          </Button>
        )}
        <Button onClick={onRemove}>{t("friends.remove")}</Button>
        <Button variant="danger" onClick={onBlock}>
          {t("friends.block")}
        </Button>
        <IconButton label={t("action.close")} onClick={onClose}>
          <X />
        </IconButton>
      </header>
      {join.progress}
      {join.error && (
        <div className="px-5 pt-3">
          <ErrorText>{join.error}</ErrorText>
        </div>
      )}
      <ol ref={log} className="min-h-0 flex-1 space-y-2 overflow-y-auto px-5 py-4">
        {count === 0 && !messages.isPending && (
          <li className="py-6 text-center text-sm text-muted">
            {t("friends.chat.empty", { name: display(friend) })}
          </li>
        )}
        {messages.data?.map((m) => (
          <li key={m.id} className={`group flex items-center gap-2 ${m.mine ? "justify-end" : ""}`}>
            <div
              className={`max-w-[75%] rounded-lg px-3 py-1.5 text-sm break-words whitespace-pre-wrap ${m.mine ? "bg-accent text-accent-fg" : "bg-raised"}`}
              title={new Date(m.createdAt).toLocaleString()}
            >
              {m.body}
            </div>
            {!m.mine && (
              <button
                type="button"
                onClick={() => setReporting(m)}
                className="text-xs text-muted underline opacity-0 group-hover:opacity-100 hover:text-fg focus-visible:opacity-100"
              >
                {t("friends.report")}
              </button>
            )}
          </li>
        ))}
      </ol>
      <form
        className="flex gap-2 border-t border-line px-5 py-3"
        onSubmit={(e) => {
          e.preventDefault();
          if (text.trim()) send.mutate(text);
        }}
      >
        <input
          className={inputClass}
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={t("friends.chat.placeholder")}
          aria-label={t("friends.chat.placeholder")}
          maxLength={1000}
          autoFocus
        />
        <IconButton label={t("friends.chat.send")} type="submit" disabled={send.isPending || !text.trim()}>
          <Send />
        </IconButton>
      </form>
      <ReportDialog
        message={reporting}
        onClose={() => setReporting(null)}
        onDone={(blocked) => {
          setReporting(null);
          onReported(blocked);
        }}
      />
      {errorText(messages.error ?? send.error) && (
        <div className="px-5 pb-3">
          <ErrorText>{errorText(messages.error ?? send.error)}</ErrorText>
        </div>
      )}
    </div>
  );
}

const REASONS = ["harassment", "inappropriate", "scam", "spam", "other"] as const;

/** Sends a received message to the FluxWB admins, optionally blocking the sender. */
function ReportDialog({
  message,
  onClose,
  onDone,
}: {
  message: Message | null;
  onClose: () => void;
  onDone: (blocked: boolean) => void;
}) {
  const [reason, setReason] = useState<(typeof REASONS)[number]>("harassment");
  const [note, setNote] = useState("");
  const [block, setBlock] = useState(true);
  const report = useMutation({
    mutationFn: (m: Message) => call("POST", "/reports", { messageId: m.id, reason, note, block }),
    onSuccess: () => {
      setNote("");
      onDone(block);
    },
  });
  return (
    <Modal open={message !== null} onClose={onClose} title={t("friends.report.title")}>
      <form
        className="space-y-3 text-sm"
        onSubmit={(e) => {
          e.preventDefault();
          if (message) report.mutate(message);
        }}
      >
        <blockquote className="max-h-40 overflow-y-auto rounded-md border-l-2 border-accent bg-raised px-3 py-2 break-words whitespace-pre-wrap">
          {message?.body}
        </blockquote>
        <label className="block space-y-1">
          <span className="text-xs text-muted">{t("friends.report.why")}</span>
          <select
            className={inputClass}
            value={reason}
            onChange={(e) => setReason(e.target.value as (typeof REASONS)[number])}
          >
            {REASONS.map((r) => (
              <option key={r} value={r}>
                {t(`friends.report.reason.${r}`)}
              </option>
            ))}
          </select>
        </label>
        <label className="block space-y-1">
          <span className="text-xs text-muted">{t("friends.report.note")}</span>
          <textarea
            className={inputClass}
            rows={3}
            maxLength={500}
            value={note}
            onChange={(e) => setNote(e.target.value)}
          />
        </label>
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={block} onChange={(e) => setBlock(e.target.checked)} />
          {t("friends.report.block")}
        </label>
        <p className="text-xs text-muted">{t("friends.report.fine")}</p>
        {errorText(report.error) && <ErrorText>{errorText(report.error)}</ErrorText>}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("action.cancel")}</Button>
          <Button type="submit" variant="primary" disabled={report.isPending}>
            {t("friends.report")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}

/** Joins a friend's server with an instance like theirs: same version and loader, else the selected one. */
function useJoin() {
  const instances = useInstances().data ?? [];
  const { selectedInstanceId, selectInstance, setView } = useUi();
  const { jobId, progress, run } = useJob();
  const [error, setError] = useState<string | null>(null);
  const start = async (f: Friend) => {
    const p = f.presence;
    const server = p.server;
    const usable = instances.filter((i) => !i.missing);
    const inst =
      usable.find((i) => i.mcVersion === p.mcVersion && (i.loader ?? null) === (p.loader ?? null)) ??
      usable.find((i) => i.id === selectedInstanceId);
    if (!inst || !server) return setError(t("friends.join.noInstance", { version: p.mcVersion ?? "?" }));
    setError(null);
    if (
      !(await ask(t("friends.join.confirm", { server, instance: inst.name }), { okLabel: t("friends.join") }))
    )
      return;
    run((id) => api.launchInstance(inst.id, id, { type: "server", address: server }))
      .then(() => {
        selectInstance(inst.id);
        setView("console");
      })
      .catch((e) => {
        if (!String(e).includes("Cancelled")) setError(String(e));
      });
  };
  return {
    start,
    busy: jobId !== null,
    error,
    progress: jobId && (
      <div className="px-5 pt-3">
        <Progress
          done={progress?.done ?? 0}
          total={progress?.total ?? 0}
          label={progress?.label ?? ""}
          onCancel={() => void api.cancelJob(jobId)}
        />
      </div>
    ),
  };
}

function Settings({ social, act }: { social: Social; act: (f: () => Promise<unknown>) => void }) {
  const [username, setUsername] = useState(social.me.username ?? "");
  const [privacy, setLocalPrivacy] = useState(social.me.privacy);
  const writes = useRef<Promise<unknown>>(Promise.resolve());
  const saved = useRef(social.me.privacy);
  const setPrivacy = (change: Partial<Privacy>) => {
    const next = { ...privacy, ...change };
    setLocalPrivacy(next);
    // One write at a time, each carrying every setting, so a quick second change can't undo the first.
    act(
      () =>
        (writes.current = writes.current
          .catch(() => null)
          .then(() => call("PUT", "/me/privacy", next))
          .then(
            () => void (saved.current = next),
            (e: unknown) => {
              // Show what the server still has, not a setting that didn't save.
              setLocalPrivacy(saved.current);
              throw e;
            },
          )),
    );
  };
  const row = "flex items-center justify-between gap-4 py-2.5 text-sm";
  return (
    <div className="mx-auto max-w-2xl space-y-6 px-6 py-5">
      <section>
        <h2 className="text-sm font-semibold">{t("friends.you")}</h2>
        <form
          className="mt-2 flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            act(() => call("PUT", "/me/username", { username }));
          }}
        >
          <input
            className={inputClass}
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            aria-label={t("friends.username")}
            maxLength={20}
          />
          <Button type="submit" disabled={username === social.me.username}>
            {t("action.save")}
          </Button>
        </form>
        <p className="mt-1.5 text-xs text-muted">
          {social.me.minecraftName
            ? t("friends.linked", { name: social.me.minecraftName })
            : t("friends.notLinked")}
        </p>
      </section>
      <section>
        <h2 className="text-sm font-semibold">{t("friends.privacy")}</h2>
        <div className="mt-1 divide-y divide-line">
          {(["appearOffline", "hideInstance", "hideServer"] as const).map((k) => (
            <label key={k} className={row}>
              <span>{t(`friends.privacy.${k}`)}</span>
              <Switch
                checked={privacy[k]}
                label={t(`friends.privacy.${k}`)}
                onChange={() => setPrivacy({ [k]: !privacy[k] })}
              />
            </label>
          ))}
          <label className={row}>
            <span>{t("friends.privacy.requests")}</span>
            <select
              className={inputClass.replace("w-full", "w-auto")}
              value={privacy.friendRequests}
              onChange={(e) => setPrivacy({ friendRequests: e.target.value as Privacy["friendRequests"] })}
            >
              <option value="everyone">{t("friends.privacy.everyone")}</option>
              <option value="friends_of_friends">{t("friends.privacy.friendsOfFriends")}</option>
              <option value="nobody">{t("friends.privacy.nobody")}</option>
            </select>
          </label>
        </div>
      </section>
      <PeopleList
        title={t("friends.outgoing")}
        people={social.outgoing}
        action={t("action.cancel")}
        onAction={(p) => act(() => call("DELETE", `/friends${rel(p.id)}`))}
      />
      <PeopleList
        title={t("friends.blocked")}
        people={social.blocked}
        action={t("friends.unblock")}
        onAction={(p) => act(() => call("DELETE", `/blocks${rel(p.id)}`))}
      />
    </div>
  );
}

function PeopleList({
  title,
  people,
  action,
  onAction,
}: {
  title: string;
  people: SocialPerson[];
  action: string;
  onAction: (p: SocialPerson) => void;
}) {
  if (people.length === 0) return null;
  return (
    <section>
      <h2 className="text-sm font-semibold">{title}</h2>
      <ul className="mt-1 divide-y divide-line">
        {people.map((p) => (
          <li key={p.id} className="flex items-center gap-3 py-2">
            <Avatar p={p} />
            <span className="min-w-0 flex-1 truncate text-sm">{display(p)}</span>
            <Button onClick={() => onAction(p)}>{action}</Button>
          </li>
        ))}
      </ul>
    </section>
  );
}
