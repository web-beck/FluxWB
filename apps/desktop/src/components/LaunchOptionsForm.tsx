import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { api, type LaunchOptions, type OnLaunch } from "../lib/api";
import { t, type MessageKey } from "../lib/i18n";
import { Button, ErrorText, inputClass } from "./ui";

/** FluxWB's own defaults, under the global ones (mirrors launch/options.rs). */
export const BUILT_IN: LaunchOptions = {
  javaPath: null,
  minMemoryMb: 512,
  maxMemoryMb: 2048,
  jvmArgs: null,
  env: {},
  width: null,
  height: null,
  fullscreen: false,
  preLaunch: null,
  postExit: null,
  onLaunch: "stay",
};

export const EMPTY: LaunchOptions = {
  javaPath: null,
  minMemoryMb: null,
  maxMemoryMb: null,
  jvmArgs: null,
  env: {},
  width: null,
  height: null,
  fullscreen: null,
  preLaunch: null,
  postExit: null,
  onLaunch: null,
};

/** `own` with unset fields taken from `base`; environment entries merge. */
export function over(own: LaunchOptions, base: LaunchOptions): LaunchOptions {
  const out = { ...base, env: { ...base.env, ...own.env } };
  for (const k of Object.keys(own) as (keyof LaunchOptions)[])
    if (k !== "env" && own[k] !== null) Object.assign(out, { [k]: own[k] });
  return out;
}

const envText = (env: Record<string, string>) =>
  Object.entries(env)
    .map(([k, v]) => `${k}=${v}`)
    .join("\n");

function parseEnv(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of text.split("\n")) {
    if (!line.trim()) continue;
    const i = line.indexOf("=");
    out[(i < 0 ? line : line.slice(0, i)).trim()] = i < 0 ? "" : line.slice(i + 1);
  }
  return out;
}

const text = (v: string) => (v.trim() ? v : null);
const num = (v: string) => (v.trim() && Number.isFinite(Number(v)) ? Math.round(Number(v)) : null);

/**
 * Launch options with every unset field showing what it inherits. Used for an instance's
 * settings and for the global defaults.
 */
export function LaunchOptionsForm({
  value,
  inherited,
  onSave,
  saving,
  error,
}: {
  value: LaunchOptions;
  /** What unset fields fall back to, shown as placeholders. */
  inherited: LaunchOptions;
  onSave: (o: LaunchOptions) => void;
  saving: boolean;
  error: unknown;
}) {
  const [draft, setDraft] = useState(value);
  const [env, setEnv] = useState(envText(value.env));
  const system = useQuery({ queryKey: ["systemMemory"], queryFn: api.systemMemoryMb, staleTime: Infinity });
  const set = (patch: Partial<LaunchOptions>) => setDraft((d) => ({ ...d, ...patch }));
  const dirty = JSON.stringify(draft) !== JSON.stringify(value) || env !== envText(value.env);
  const maxMb = draft.maxMemoryMb ?? inherited.maxMemoryMb ?? 2048;
  const total = system.data ?? 0;
  const top = Math.max(1024, Math.floor((total || 16384) / 256) * 256);

  return (
    <form
      className="space-y-5"
      onSubmit={(e) => {
        e.preventDefault();
        onSave({ ...draft, env: parseEnv(env) });
      }}
    >
      <Field label="launch.memory" hint={total ? t("launch.memory.system", { mb: total }) : undefined}>
        <div className="flex items-center gap-3">
          <input
            type="range"
            min={512}
            max={top}
            step={256}
            value={Math.min(maxMb, top)}
            onChange={(e) => set({ maxMemoryMb: Number(e.target.value) })}
            aria-label={t("launch.memory.max")}
            className="flex-1 accent-accent"
          />
          <span
            className={`w-24 text-right text-sm tabular-nums ${draft.maxMemoryMb === null ? "text-muted" : ""}`}
          >
            {maxMb} MB
          </span>
        </div>
        {total > 0 && maxMb > total * 0.75 && (
          <p className="text-xs text-danger">{t("launch.memory.tooMuch")}</p>
        )}
        <div className="flex items-center gap-2 text-xs text-muted">
          <label className="flex items-center gap-2">
            {t("launch.memory.min")}
            <input
              type="number"
              min={256}
              step={256}
              value={draft.minMemoryMb ?? ""}
              placeholder={String(inherited.minMemoryMb ?? "")}
              onChange={(e) => set({ minMemoryMb: num(e.target.value) })}
              className={`${inputClass} max-w-24`}
            />
            MB
          </label>
          {(draft.maxMemoryMb !== null || draft.minMemoryMb !== null) && (
            <button
              type="button"
              className="ml-auto underline hover:text-fg"
              onClick={() => set({ maxMemoryMb: null, minMemoryMb: null })}
            >
              {t("launch.useDefault")}
            </button>
          )}
        </div>
      </Field>

      <Field label="launch.java" hint={t("launch.java.hint")}>
        <div className="flex gap-2">
          <input
            value={draft.javaPath ?? ""}
            placeholder={inherited.javaPath ?? t("launch.java.auto")}
            onChange={(e) => set({ javaPath: text(e.target.value) })}
            aria-label={t("launch.java")}
            className={inputClass}
          />
          <Button
            onClick={() =>
              void open({ multiple: false, directory: false }).then((p) => {
                if (typeof p === "string") set({ javaPath: p });
              })
            }
          >
            {t("launch.browse")}
          </Button>
        </div>
      </Field>

      <Field label="launch.jvmArgs">
        <input
          value={draft.jvmArgs ?? ""}
          placeholder={inherited.jvmArgs ?? "-XX:+UseG1GC"}
          onChange={(e) => set({ jvmArgs: text(e.target.value) })}
          aria-label={t("launch.jvmArgs")}
          className={`${inputClass} font-mono text-xs`}
        />
      </Field>

      <Field label="launch.env" hint={t("launch.env.hint")}>
        <textarea
          value={env}
          onChange={(e) => setEnv(e.target.value)}
          placeholder={envText(inherited.env) || "KEY=value"}
          rows={3}
          aria-label={t("launch.env")}
          className={`${inputClass} font-mono text-xs`}
        />
      </Field>

      <Field label="launch.window">
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <input
            type="number"
            min={1}
            value={draft.width ?? ""}
            placeholder={String(inherited.width ?? 854)}
            onChange={(e) => set({ width: num(e.target.value) })}
            aria-label={t("launch.width")}
            className={`${inputClass} max-w-24`}
          />
          ×
          <input
            type="number"
            min={1}
            value={draft.height ?? ""}
            placeholder={String(inherited.height ?? 480)}
            onChange={(e) => set({ height: num(e.target.value) })}
            aria-label={t("launch.height")}
            className={`${inputClass} max-w-24`}
          />
          <Choice
            visible
            label="launch.fullscreen"
            value={draft.fullscreen === null ? "" : String(draft.fullscreen)}
            inherited={t(inherited.fullscreen ? "launch.yes" : "launch.no")}
            options={[
              ["true", "launch.yes"],
              ["false", "launch.no"],
            ]}
            onChange={(v) => set({ fullscreen: v === "" ? null : v === "true" })}
          />
        </div>
      </Field>

      <Field label="launch.onLaunch">
        <Choice
          label="launch.onLaunch"
          value={draft.onLaunch ?? ""}
          inherited={t(`launch.onLaunch.${inherited.onLaunch ?? "stay"}`)}
          options={(["stay", "minimize", "hide"] as OnLaunch[]).map((o) => [o, `launch.onLaunch.${o}`])}
          onChange={(v) => set({ onLaunch: (v || null) as OnLaunch | null })}
        />
      </Field>

      <Field label="launch.hooks" hint={t("launch.hooks.hint")}>
        <input
          value={draft.preLaunch ?? ""}
          placeholder={inherited.preLaunch ?? t("launch.preLaunch")}
          onChange={(e) => set({ preLaunch: text(e.target.value) })}
          aria-label={t("launch.preLaunch")}
          className={`${inputClass} font-mono text-xs`}
        />
        <input
          value={draft.postExit ?? ""}
          placeholder={inherited.postExit ?? t("launch.postExit")}
          onChange={(e) => set({ postExit: text(e.target.value) })}
          aria-label={t("launch.postExit")}
          className={`${inputClass} font-mono text-xs`}
        />
      </Field>

      {Boolean(error) && <ErrorText>{String(error)}</ErrorText>}
      <div className="flex gap-2">
        <Button variant="primary" type="submit" disabled={saving || !dirty}>
          {t("launch.save")}
        </Button>
        {dirty && (
          <Button
            onClick={() => {
              setDraft(value);
              setEnv(envText(value.env));
            }}
          >
            {t("launch.revert")}
          </Button>
        )}
      </div>
    </form>
  );
}

function Field({ label, hint, children }: { label: MessageKey; hint?: string; children: ReactNode }) {
  return (
    <div className="space-y-1.5">
      <div className="text-sm font-medium">{t(label)}</div>
      {hint && <p className="text-xs text-muted">{hint}</p>}
      {children}
    </div>
  );
}

function Choice({
  label,
  value,
  inherited,
  options,
  onChange,
  visible,
}: {
  visible?: boolean;
  label: MessageKey;
  value: string;
  inherited: string;
  options: [string, MessageKey][];
  onChange: (v: string) => void;
}) {
  return (
    <label className="flex items-center gap-2 text-sm">
      <span className={visible ? "ml-2" : "sr-only"}>{t(label)}</span>
      <select
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="rounded-md border border-line bg-bg px-2 py-1.5 text-sm"
      >
        <option value="">{t("launch.inherit", { value: inherited })}</option>
        {options.map(([v, l]) => (
          <option key={v} value={v}>
            {t(l)}
          </option>
        ))}
      </select>
    </label>
  );
}
