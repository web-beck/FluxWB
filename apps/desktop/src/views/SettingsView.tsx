import { useEffect, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { ask } from "../components/ConfirmDialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, type Channel, type SecretName, type Settings } from "../lib/api";
import { formatBytes, t, type MessageKey } from "../lib/i18n";
import { useSaveSettings, useSettings } from "../hooks/useSettings";
import { ErrorText } from "../components/ui";
import { PlayerHead, accountsKey, useAccounts } from "../components/Accounts";
import { useUi } from "../store";
import { BUILT_IN, LaunchOptionsForm } from "../components/LaunchOptionsForm";
import { Copy, ExternalLink, RotateCcw } from "lucide-react";
import { COLOR_KEYS, applyColors, themeColor, type ColorKey } from "../lib/colors";
import { getVersion } from "@tauri-apps/api/app";
import { checkForUpdate, installUpdate, useAppUpdate } from "../hooks/useAppUpdate";

const CHANNELS: Channel[] = ["release", "beta", "alpha"];
const SCHEDULES = [0, 6, 12, 24];

export function SettingsView() {
  const { data: settings } = useSettings();
  const save = useSaveSettings();
  if (!settings) return null;

  const update = (patch: Partial<Settings>) => save.mutate({ ...settings, ...patch });
  const toggleChannel = (c: Channel) =>
    update({
      allowedChannels: settings.allowedChannels.includes(c)
        ? settings.allowedChannels.filter((x) => x !== c)
        : CHANNELS.filter((x) => x === c || settings.allowedChannels.includes(x)),
    });

  return (
    <div className="mx-auto max-w-2xl space-y-8 px-6 py-8">
      <h2 className="text-xl font-semibold">{t("nav.settings")}</h2>
      {save.error && <ErrorText>{String(save.error)}</ErrorText>}

      <Section title="settings.accounts">
        <MinecraftAccounts />
      </Section>

      <Section title="settings.cloud" hint="settings.cloud.hint">
        <FluxAccount />
      </Section>

      <Section title="settings.appearance">
        <Row label={t("settings.theme")}>
          <div role="radiogroup" aria-label={t("settings.theme")} className="flex rounded-md bg-raised p-0.5">
            {(["dark", "light"] as const).map((theme) => (
              <button
                key={theme}
                type="button"
                role="radio"
                aria-checked={settings.theme === theme}
                onClick={() => update({ theme })}
                className={`rounded px-3 py-1 text-sm ${
                  settings.theme === theme ? "bg-surface font-medium shadow-sm" : "text-muted hover:text-fg"
                }`}
              >
                {t(`settings.theme.${theme}`)}
              </button>
            ))}
          </div>
        </Row>
        <CustomColors settings={settings} onSave={(colors) => update({ colors })} />
      </Section>

      <Section title="settings.game" hint="settings.game.hint">
        <div className="py-3">
          <LaunchOptionsForm
            key={JSON.stringify(settings.launch)}
            value={settings.launch}
            inherited={BUILT_IN}
            onSave={(launch) => update({ launch })}
            saving={save.isPending}
            error={null}
          />
        </div>
      </Section>

      <Section title="settings.updates">
        <Row label={t("settings.channels")} hint={t("settings.channels.hint")}>
          <div className="flex gap-4">
            {CHANNELS.map((c) => (
              <label key={c} className="flex items-center gap-1.5 text-sm">
                <input
                  type="checkbox"
                  checked={settings.allowedChannels.includes(c)}
                  // The last allowed channel can't be removed.
                  disabled={settings.allowedChannels.length === 1 && settings.allowedChannels[0] === c}
                  onChange={() => toggleChannel(c)}
                  className="accent-accent"
                />
                {t(`settings.channel.${c}`)}
              </label>
            ))}
          </div>
        </Row>
        <Row label={t("settings.autoLaunch")}>
          <input
            type="checkbox"
            aria-label={t("settings.autoLaunch")}
            checked={settings.autoCheckOnLaunch}
            onChange={(e) => update({ autoCheckOnLaunch: e.target.checked })}
            className="size-4 accent-accent"
          />
        </Row>
        <Row label={t("settings.notify")} hint={t("settings.notify.hint")}>
          <input
            type="checkbox"
            aria-label={t("settings.notify")}
            checked={settings.notifyUpdates}
            onChange={(e) => update({ notifyUpdates: e.target.checked })}
            className="size-4 accent-accent"
          />
        </Row>
        <Row label={t("settings.schedule")}>
          <select
            aria-label={t("settings.schedule")}
            value={settings.autoCheckHours}
            onChange={(e) => update({ autoCheckHours: Number(e.target.value) })}
            className="rounded-md border border-line bg-bg px-2 py-1 text-sm"
          >
            {SCHEDULES.map((h) => (
              <option key={h} value={h}>
                {h === 0 ? t("settings.schedule.off") : t("settings.schedule.hours", { n: h })}
              </option>
            ))}
          </select>
        </Row>
      </Section>

      <Section title="settings.browse">
        <Row label={t("settings.prefer")} hint={t("settings.prefer.hint")}>
          <select
            aria-label={t("settings.prefer")}
            value={settings.preferSource}
            onChange={(e) => update({ preferSource: e.target.value as Settings["preferSource"] })}
            className="rounded-md border border-line bg-bg px-2 py-1 text-sm"
          >
            <option value="modrinth">{t("source.modrinth")}</option>
            <option value="curseforge">{t("source.curseforge")}</option>
          </select>
        </Row>
      </Section>

      <Section title="settings.downloads">
        <Row label={t("settings.concurrency")}>
          <input
            type="number"
            min={1}
            max={16}
            aria-label={t("settings.concurrency")}
            value={settings.downloadConcurrency}
            onChange={(e) => {
              const n = Number(e.target.value);
              if (Number.isInteger(n) && n >= 1 && n <= 16) update({ downloadConcurrency: n });
            }}
            className="w-20 rounded-md border border-line bg-bg px-2 py-1 text-sm"
          />
        </Row>
      </Section>

      <Section title="settings.cache">
        <Row label={t("settings.cache.clear")} hint={t("settings.cache.hint")}>
          <ClearCache />
        </Row>
      </Section>

      <Section title="settings.keys" hint="settings.keys.hint">
        <KeyRow
          name="curseforge"
          label="settings.key.curseforge"
          help="settings.key.curseforge.help"
          url="https://console.curseforge.com/"
        />
        <KeyRow name="github" label="settings.key.github" help="settings.key.github.help" />
      </Section>

      <Section title="settings.storage">
        <DataDirRow />
      </Section>

      <Section title="appUpdate.section" hint="appUpdate.hint">
        <AppVersionRow />
      </Section>
    </div>
  );
}

/** FluxWB's version, and a manual check for a newer release. */
function AppVersionRow() {
  const version = useQuery({ queryKey: ["appVersion"], queryFn: getVersion, staleTime: Infinity });
  const { status, update, done, total, error } = useAppUpdate();
  const state =
    status === "checking"
      ? t("appUpdate.checking")
      : status === "downloading"
        ? t("appUpdate.downloading", {
            version: update?.version ?? "",
            done: formatBytes(done),
            total: formatBytes(total),
          })
        : status === "ready"
          ? t("appUpdate.ready", { version: update?.version ?? "" })
          : status === "latest"
            ? t("appUpdate.latest")
            : undefined;
  return (
    <div className="py-3">
      <Row label={t("appUpdate.version", { version: version.data ?? "…" })} hint={state}>
        {status === "ready" ? (
          <SmallButton onClick={() => void installUpdate()}>{t("appUpdate.restart")}</SmallButton>
        ) : (
          <SmallButton
            disabled={status === "checking" || status === "downloading"}
            onClick={() => void checkForUpdate()}
          >
            {t("appUpdate.check")}
          </SmallButton>
        )}
      </Row>
      {status === "error" && <ErrorText>{t("appUpdate.failed", { error: error ?? "" })}</ErrorText>}
    </div>
  );
}

function KeyRow({
  name,
  label,
  help,
  url,
}: {
  name: SecretName;
  label: MessageKey;
  help: MessageKey;
  url?: string;
}) {
  const qc = useQueryClient();
  const status = useQuery({ queryKey: ["secrets"], queryFn: api.secretStatus });
  const [value, setValue] = useState("");
  const done = () => {
    setValue("");
    return qc.invalidateQueries({ queryKey: ["secrets"] });
  };
  const set = useMutation({ mutationFn: () => api.setSecret(name, value), onSuccess: done });
  const clear = useMutation({ mutationFn: () => api.clearSecret(name), onSuccess: done });
  const saved = status.data?.[name];
  const error = status.error ?? set.error ?? clear.error;

  return (
    <div className="space-y-2 py-3">
      <div className="flex items-center justify-between">
        <span className="text-sm">{t(label)}</span>
        <span className={`text-xs ${saved ? "text-accent" : "text-muted"}`}>
          {saved ? t("settings.key.saved") : t("settings.key.notSet")}
        </span>
      </div>
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          if (value.trim()) set.mutate();
        }}
      >
        <input
          type="password"
          autoComplete="off"
          value={value}
          onChange={(e) => setValue(e.target.value)}
          placeholder={t("settings.key.placeholder")}
          aria-label={t(label)}
          className="min-w-0 flex-1 rounded-md border border-line bg-bg px-3 py-1.5 text-sm placeholder:text-muted"
        />
        <button
          type="submit"
          disabled={!value.trim() || set.isPending}
          className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-accent-fg disabled:opacity-40"
        >
          {t("action.save")}
        </button>
        {saved && (
          <button
            type="button"
            onClick={() => clear.mutate()}
            className="rounded-md border border-line px-3 py-1.5 text-sm text-muted hover:text-fg"
          >
            {t("action.clear")}
          </button>
        )}
      </form>
      {url ? (
        <button type="button" onClick={() => openUrl(url)} className="text-xs text-accent hover:underline">
          {t(help)}
        </button>
      ) : (
        <p className="text-xs text-muted">{t(help)}</p>
      )}
      {error && <ErrorText>{String(error)}</ErrorText>}
    </div>
  );
}

function DataDirRow() {
  const dir = useQuery({ queryKey: ["dataDir"], queryFn: api.getDataDir });
  const move = useMutation({
    mutationFn: async (path: string | null) => {
      const target = path ?? dir.data?.default ?? "";
      if (await ask(t("settings.dataDir.confirm", { path: target }), { kind: "warning" })) {
        await api.moveDataDir(path);
      }
    },
  });
  if (!dir.data) return null;
  const isDefault = dir.data.current === dir.data.default;

  const choose = async () => {
    const picked = await open({ directory: true, defaultPath: dir.data?.current });
    if (typeof picked === "string") move.mutate(picked);
  };

  return (
    <div className="space-y-2 py-3">
      <span className="text-sm">{t("settings.dataDir")}</span>
      <p className="text-xs text-muted">{t("settings.dataDir.hint")}</p>
      {dir.data.fallback && <ErrorText>{t("settings.dataDir.fallback")}</ErrorText>}
      <div className="flex items-center gap-2">
        <code
          className="min-w-0 flex-1 truncate rounded-md bg-raised px-3 py-1.5 text-xs"
          title={dir.data.current}
        >
          {dir.data.current}{" "}
          {isDefault && <span className="text-muted">{t("settings.dataDir.default")}</span>}
        </code>
        <button
          type="button"
          onClick={choose}
          disabled={move.isPending}
          className="rounded-md border border-line px-3 py-1.5 text-sm hover:bg-raised disabled:opacity-40"
        >
          {t("settings.dataDir.change")}
        </button>
        {!isDefault && (
          <button
            type="button"
            onClick={() => move.mutate(null)}
            disabled={move.isPending}
            className="rounded-md border border-line px-3 py-1.5 text-sm text-muted hover:text-fg disabled:opacity-40"
          >
            {t("settings.dataDir.reset")}
          </button>
        )}
      </div>
      {move.error && <ErrorText>{String(move.error)}</ErrorText>}
    </div>
  );
}

function Section({ title, hint, children }: { title: MessageKey; hint?: MessageKey; children: ReactNode }) {
  return (
    <section>
      <h3 className="text-xs font-semibold tracking-wide text-muted uppercase">{t(title)}</h3>
      {hint && <p className="mt-1 text-xs text-muted">{t(hint)}</p>}
      <div className="mt-2 divide-y divide-line rounded-lg border border-line bg-surface px-4">
        {children}
      </div>
    </section>
  );
}

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 py-3">
      <div>
        <div className="text-sm">{label}</div>
        {hint && <div className="mt-0.5 text-xs text-muted">{hint}</div>}
      </div>
      {children}
    </div>
  );
}

/** Color pickers over the theme; changes show at once and save shortly after. */
function CustomColors({
  settings,
  onSave,
}: {
  settings: Settings;
  onSave: (colors: Settings["colors"]) => void;
}) {
  const [draft, setDraft] = useState(settings.colors);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  const change = (next: Settings["colors"]) => {
    setDraft(next);
    applyColors(next);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => onSave(next), 300);
  };
  const set = (key: ColorKey, value: string | null) => {
    change(Object.fromEntries(Object.entries({ ...draft, [key]: value }).filter(([, v]) => v)));
  };
  const custom = Object.keys(draft).length > 0;

  return (
    <div className="py-3">
      <div className="flex items-center justify-between gap-6">
        <div>
          <div className="text-sm">{t("settings.colors")}</div>
          <div className="mt-0.5 text-xs text-muted">{t("settings.colors.hint")}</div>
        </div>
        {custom && (
          <button
            type="button"
            onClick={() => change({})}
            className="flex items-center gap-1.5 rounded-md border border-line px-3 py-1 text-sm hover:bg-raised"
          >
            <RotateCcw className="size-3.5" aria-hidden />
            {t("settings.colors.reset")}
          </button>
        )}
      </div>
      <div className="mt-3 grid grid-cols-4 gap-2">
        {COLOR_KEYS.map((key) => {
          const value = draft[key];
          const label = t(`settings.color.${key}`);
          return (
            <div key={key} className="flex items-center gap-2 rounded-md border border-line px-2 py-1.5">
              <input
                type="color"
                aria-label={label}
                value={value ?? themeColor(settings.theme, key)}
                onChange={(e) => set(key, e.target.value)}
                className="size-7 shrink-0 cursor-pointer rounded border-0 bg-transparent p-0"
              />
              <span className={`min-w-0 flex-1 truncate text-xs ${value ? "" : "text-muted"}`}>{label}</span>
              {value && (
                <button
                  type="button"
                  onClick={() => set(key, null)}
                  aria-label={t("settings.colors.resetOne", { name: label })}
                  title={t("settings.colors.resetOne", { name: label })}
                  className="rounded p-0.5 text-muted hover:bg-raised hover:text-fg"
                >
                  <RotateCcw className="size-3" aria-hidden />
                </button>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

function ClearCache() {
  const clear = useMutation({ mutationFn: api.clearCache });
  return (
    <div className="flex items-center gap-2">
      <button
        type="button"
        onClick={() => clear.mutate()}
        disabled={clear.isPending}
        className="rounded-md border border-line px-3 py-1 text-sm hover:bg-raised"
      >
        {t("settings.cache.clear")}
      </button>
      {clear.isSuccess && <span className="text-xs text-muted">{t("settings.cache.done")}</span>}
      {clear.error && <ErrorText>{String(clear.error)}</ErrorText>}
    </div>
  );
}

function MinecraftAccounts() {
  const qc = useQueryClient();
  const accounts = useAccounts();
  const openDialog = useUi((s) => s.openDialog);
  const [copied, setCopied] = useState<string | null>(null);
  const refresh = () => void qc.invalidateQueries({ queryKey: accountsKey });
  const check = useMutation({ mutationFn: api.checkAccount, onSettled: refresh });
  const activate = useMutation({ mutationFn: api.setActiveAccount, onSuccess: refresh });
  const remove = useMutation({
    mutationFn: async (a: { uuid: string; name: string }) => {
      if (await ask(t("accounts.remove.confirm", { name: a.name }), { kind: "warning" }))
        await api.removeAccount(a.uuid);
    },
    onSuccess: refresh,
  });
  const dashed = (u: string) =>
    `${u.slice(0, 8)}-${u.slice(8, 12)}-${u.slice(12, 16)}-${u.slice(16, 20)}-${u.slice(20)}`;
  const error = check.error ?? activate.error ?? remove.error ?? accounts.error;

  return (
    <div className="space-y-3">
      {error && <ErrorText>{String(error)}</ErrorText>}
      <ul className="space-y-2">
        {accounts.data?.map((a) => (
          <li key={a.uuid} className="flex items-center gap-3 rounded-lg border border-line p-3">
            <PlayerHead account={a} size={36} />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 text-sm font-medium">
                {a.name}
                {a.active && (
                  <span className="rounded bg-raised px-1.5 py-0.5 text-[10px] text-muted">
                    {t("accounts.active")}
                  </span>
                )}
                {a.needsLogin && <span className="text-[10px] text-danger">{t("accounts.signInAgain")}</span>}
              </div>
              <div className="flex items-center gap-1 font-mono text-[11px] text-muted">
                {dashed(a.uuid)}
                <button
                  type="button"
                  aria-label={t("accounts.copyUuid")}
                  onClick={() => {
                    void navigator.clipboard.writeText(dashed(a.uuid));
                    setCopied(a.uuid);
                  }}
                  className="hover:text-fg"
                >
                  <Copy className="size-3" aria-hidden />
                </button>
                {copied === a.uuid && <span className="font-sans">{t("accounts.copied")}</span>}
              </div>
            </div>
            <button
              type="button"
              onClick={() => void openUrl(`https://namemc.com/profile/${dashed(a.uuid)}`)}
              className="flex items-center gap-1 text-xs text-muted hover:text-fg"
            >
              {t("accounts.nameHistory")} <ExternalLink className="size-3" aria-hidden />
            </button>
            {a.needsLogin ? (
              <SmallButton onClick={() => openDialog("account")}>{t("accounts.signInAgain")}</SmallButton>
            ) : (
              <SmallButton onClick={() => check.mutate(a.uuid)} disabled={check.isPending}>
                {t("accounts.check")}
              </SmallButton>
            )}
            {!a.active && (
              <SmallButton onClick={() => activate.mutate(a.uuid)}>{t("accounts.makeActive")}</SmallButton>
            )}
            <SmallButton onClick={() => remove.mutate(a)}>{t("accounts.remove")}</SmallButton>
          </li>
        ))}
      </ul>
      <SmallButton onClick={() => openDialog("account")}>{t("accounts.add")}</SmallButton>
    </div>
  );
}

function SmallButton(props: { onClick: () => void; disabled?: boolean; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={props.onClick}
      disabled={props.disabled}
      className="rounded-md border border-line px-2.5 py-1 text-xs hover:bg-raised disabled:opacity-50"
    >
      {props.children}
    </button>
  );
}

/** The optional FluxWB account: sign in through the website, see and end sessions. */
function FluxAccount() {
  const qc = useQueryClient();
  const account = useQuery({ queryKey: ["cloudAccount"], queryFn: api.cloudAccount });
  const user = account.data ?? null;
  const [jobId, setJobId] = useState<string | null>(null);
  const changed = () => {
    void qc.invalidateQueries({ queryKey: ["cloudAccount"] });
    void qc.invalidateQueries({ queryKey: ["cloudSessions"] });
  };
  const sessions = useQuery({
    queryKey: ["cloudSessions"],
    queryFn: api.cloudSessions,
    enabled: user !== null,
    retry: false,
  });
  const signIn = useMutation({
    mutationFn: async () => {
      const id = crypto.randomUUID();
      setJobId(id);
      try {
        return await api.cloudSignIn(id);
      } finally {
        setJobId(null);
      }
    },
    onSuccess: changed,
  });
  const revoke = useMutation({ mutationFn: api.cloudRevokeSession, onSettled: changed });
  const signOut = useMutation({ mutationFn: api.cloudSignOut, onSettled: changed });
  const error = [signIn.error, sessions.error, revoke.error, signOut.error].find(
    (e) => e && !String(e).includes("Cancelled"),
  );

  if (!user) {
    return (
      <div className="space-y-2 py-3">
        {jobId ? (
          <div className="flex items-center gap-3 text-sm">
            <span className="text-muted">{t("cloud.waiting")}</span>
            <SmallButton onClick={() => void api.cancelJob(jobId)}>{t("action.cancel")}</SmallButton>
          </div>
        ) : (
          <SmallButton onClick={() => signIn.mutate()}>{t("cloud.signIn")}</SmallButton>
        )}
        {error && <ErrorText>{String(error)}</ErrorText>}
      </div>
    );
  }
  return (
    <div className="space-y-3 py-3">
      <div className="flex items-center gap-3">
        {user.picture ? (
          <img src={user.picture} alt="" className="size-9 rounded-full" referrerPolicy="no-referrer" />
        ) : null}
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium">{user.name ?? user.email}</div>
          <div className="truncate text-xs text-muted">{user.email}</div>
        </div>
        <SmallButton onClick={() => signOut.mutate()} disabled={signOut.isPending}>
          {t("cloud.signOut")}
        </SmallButton>
      </div>
      <div>
        <div className="text-xs font-medium text-muted">{t("cloud.sessions")}</div>
        {sessions.isPending && <p className="mt-1 text-xs text-muted">{t("cloud.loading")}</p>}
        <ul className="mt-1 divide-y divide-line">
          {sessions.data?.map((s) => (
            <li key={s.id} className="flex items-center gap-3 py-2 text-sm">
              <span className="min-w-0 flex-1 truncate">{s.deviceName ?? t("cloud.unknownDevice")}</span>
              {s.lastUsedAt && (
                <span className="text-xs text-muted">{new Date(s.lastUsedAt).toLocaleDateString()}</span>
              )}
              <SmallButton onClick={() => revoke.mutate(s.id)} disabled={revoke.isPending}>
                {t("cloud.revoke")}
              </SmallButton>
            </li>
          ))}
        </ul>
      </div>
      {error && <ErrorText>{String(error)}</ErrorText>}
    </div>
  );
}
