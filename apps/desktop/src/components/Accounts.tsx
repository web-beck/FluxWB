import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Plus, Settings2 } from "lucide-react";
import { api, type Account, type LoginCode } from "../lib/api";
import { t } from "../lib/i18n";
import { useUi } from "../store";
import { Button, ErrorText } from "./ui";
import { Modal } from "./Modal";

export const accountsKey = ["accounts"];
export const useAccounts = () => useQuery({ queryKey: accountsKey, queryFn: api.listAccounts });

/** The face (plus hat layer) cut out of a 64×64 skin texture, drawn pixel-sharp. */
export function PlayerHead({
  account,
  size = 32,
}: {
  account: Pick<Account, "name" | "skinUrl"> | null;
  size?: number;
}) {
  const url = account?.skinUrl?.replace(/^http:/, "https:");
  if (!url) {
    return (
      <span
        aria-hidden
        style={{ width: size, height: size }}
        className="grid shrink-0 place-items-center rounded-md bg-raised text-xs font-semibold text-muted"
      >
        {account?.name.charAt(0).toUpperCase() ?? "?"}
      </span>
    );
  }
  const k = size / 8;
  const layer = (x: number) => ({
    width: size,
    height: size,
    backgroundImage: `url("${url}")`,
    backgroundSize: `${64 * k}px ${64 * k}px`,
    backgroundPosition: `-${x * k}px -${8 * k}px`,
    imageRendering: "pixelated" as const,
  });
  return (
    <span
      aria-hidden
      className="relative shrink-0 overflow-hidden rounded-md"
      style={{ width: size, height: size }}
    >
      <span className="absolute inset-0" style={layer(8)} />
      <span className="absolute inset-0" style={layer(40)} />
    </span>
  );
}

/** "Playing as" button at the bottom of the rail, with a menu to switch accounts. */
export function AccountSwitcher() {
  const qc = useQueryClient();
  const accounts = useAccounts().data ?? [];
  const { openDialog, setSection } = useUi();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const active = accounts.find((a) => a.active) ?? null;
  const select = useMutation({
    mutationFn: (uuid: string) => api.setActiveAccount(uuid),
    onSuccess: () => void qc.invalidateQueries({ queryKey: accountsKey }),
  });

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);

  const label = active ? t("accounts.playingAs", { name: active.name }) : t("accounts.none");
  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        aria-label={label}
        title={label}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="grid size-11 place-items-center rounded-xl hover:bg-raised/60"
      >
        <PlayerHead account={active} size={28} />
        {active?.needsLogin && <span className="absolute top-1.5 right-1.5 size-2 rounded-full bg-danger" />}
      </button>
      {open && (
        <div className="absolute bottom-0 left-14 z-40 w-64 rounded-xl border border-line bg-surface p-2 shadow-2xl">
          <p className="px-2 pb-1 text-xs text-muted">{label}</p>
          <ul>
            {accounts.map((a) => (
              <li key={a.uuid}>
                <button
                  type="button"
                  onClick={() => select.mutate(a.uuid)}
                  className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-sm hover:bg-raised"
                >
                  <PlayerHead account={a} size={24} />
                  <span className="min-w-0 flex-1 truncate">{a.name}</span>
                  {a.needsLogin && (
                    <span className="text-[10px] text-danger">{t("accounts.signInAgain")}</span>
                  )}
                  {a.active && <Check className="size-4 text-accent" aria-label={t("accounts.active")} />}
                </button>
              </li>
            ))}
          </ul>
          <div className="mt-1 border-t border-line pt-1">
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                openDialog("account");
              }}
              className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-sm hover:bg-raised"
            >
              <Plus className="size-4" aria-hidden /> {t("accounts.add")}
            </button>
            <button
              type="button"
              onClick={() => {
                setOpen(false);
                setSection("settings");
              }}
              className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-sm hover:bg-raised"
            >
              <Settings2 className="size-4" aria-hidden /> {t("accounts.manage")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

/** Microsoft sign-in with a device code: shows the code, opens the browser, waits. */
export function AddAccountDialog() {
  const qc = useQueryClient();
  const { dialog, openDialog } = useUi();
  const isOpen = dialog === "account";
  const [jobId, setJobId] = useState<string | null>(null);
  const [code, setCode] = useState<LoginCode | null>(null);
  // After a Minecraft sign-in, the same Microsoft account also signs in to (or creates) FluxWB.
  const [cloudStep, setCloudStep] = useState(false);

  useEffect(() => {
    if (!jobId) return;
    const off = listen<LoginCode>("account-login-code", (e) => {
      if (e.payload.jobId === jobId) setCode(e.payload);
    });
    return () => {
      void off.then((f) => f());
    };
  }, [jobId]);

  const add = useMutation({
    mutationFn: async () => {
      const id = crypto.randomUUID();
      setCode(null);
      setJobId(id);
      return api.addAccount(id);
    },
    onSuccess: async () => {
      void qc.invalidateQueries({ queryKey: accountsKey });
      if (await api.cloudAccount().catch(() => null)) return close();
      setCloudStep(true);
      cloud.mutate();
    },
    onSettled: () => setJobId(null),
  });
  const cloud = useMutation({
    mutationFn: async () => {
      const id = crypto.randomUUID();
      setJobId(id);
      return api.cloudSignIn(id, "microsoft");
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["cloudAccount"] });
      close();
    },
    onSettled: () => setJobId(null),
  });
  const close = () => {
    if (jobId) void api.cancelJob(jobId);
    setCode(null);
    setCloudStep(false);
    add.reset();
    cloud.reset();
    openDialog(null);
  };
  const cancelled = add.error && String(add.error).includes("Cancelled");

  return (
    <Modal open={isOpen} onClose={close} title={t("accounts.add")}>
      <div className="space-y-3 text-sm">
        {cloudStep && (
          <div className="space-y-2">
            <p className="font-medium">{t("accounts.cloud.added")}</p>
            <p className="text-muted">{t("accounts.cloud.step")}</p>
            {cloud.isPending && <p className="text-xs text-muted">{t("accounts.cloud.waiting")}</p>}
            {cloud.error && !String(cloud.error).includes("Cancelled") && (
              <ErrorText>{String(cloud.error)}</ErrorText>
            )}
          </div>
        )}
        {!cloudStep && !add.isPending && !code && <p className="text-muted">{t("accounts.add.intro")}</p>}
        {add.isPending && !code && <p className="text-muted">{t("accounts.add.starting")}</p>}
        {code && add.isPending && (
          <div className="space-y-3 text-center">
            <p className="text-muted">{t("accounts.add.enter")}</p>
            <p className="font-mono text-3xl font-semibold tracking-widest select-all">{code.userCode}</p>
            <Button
              variant="primary"
              onClick={() => {
                void navigator.clipboard.writeText(code.userCode);
                void openUrl(code.verificationUri);
              }}
            >
              {t("accounts.add.open")}
            </Button>
            <p className="text-xs text-muted">{t("accounts.add.waiting")}</p>
          </div>
        )}
        {add.error && !cancelled && <ErrorText>{String(add.error)}</ErrorText>}
        <div className="flex justify-end gap-2">
          <Button onClick={close}>{t(cloudStep ? "accounts.cloud.skip" : "action.cancel")}</Button>
          {cloudStep && !cloud.isPending && (
            <Button variant="primary" onClick={() => cloud.mutate()}>
              {t("accounts.cloud.retry")}
            </Button>
          )}
          {!cloudStep && !add.isPending && (
            <Button variant="primary" onClick={() => add.mutate()}>
              {t("accounts.signIn")}
            </Button>
          )}
        </div>
        <p className="text-[11px] text-muted">
          {t(cloudStep ? "accounts.cloud.private" : "accounts.add.private")}
        </p>
      </div>
    </Modal>
  );
}
