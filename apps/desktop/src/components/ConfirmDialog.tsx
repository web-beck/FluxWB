import { create } from "zustand";
import { AlertTriangle, Info } from "lucide-react";
import { t } from "../lib/i18n";
import { Modal } from "./Modal";
import { Button } from "./ui";

interface Options {
  kind?: "warning" | "info";
  title?: string;
  okLabel?: string;
}

interface Pending extends Options {
  message: string;
  resolve: (ok: boolean) => void;
}

const useConfirm = create<{ pending: Pending | null }>(() => ({ pending: null }));

/** Asks the user to confirm, in the app's own dialog. Resolves false on Cancel or Esc. */
export function ask(message: string, options: Options = {}): Promise<boolean> {
  return new Promise((resolve) => {
    // A newer question replaces one still open, which counts as cancelled.
    useConfirm.getState().pending?.resolve(false);
    useConfirm.setState({ pending: { ...options, message, resolve } });
  });
}

function answer(ok: boolean) {
  const p = useConfirm.getState().pending;
  useConfirm.setState({ pending: null });
  p?.resolve(ok);
}

export function ConfirmDialog() {
  const p = useConfirm((s) => s.pending);
  const warning = p?.kind !== "info";
  const Icon = warning ? AlertTriangle : Info;
  return (
    <Modal open={!!p} onClose={() => answer(false)} title={p?.title ?? t("confirm.title")}>
      <div className="flex gap-3">
        <Icon className={`mt-0.5 size-5 shrink-0 ${warning ? "text-accent" : "text-muted"}`} aria-hidden />
        <p className="max-h-80 overflow-y-auto text-sm whitespace-pre-line">{p?.message}</p>
      </div>
      <div className="mt-5 flex justify-end gap-2">
        <Button onClick={() => answer(false)}>{t("action.cancel")}</Button>
        {/* autoFocus: Enter confirms, as in the system dialog this replaces. */}
        <Button variant="primary" autoFocus onClick={() => answer(true)}>
          {p?.okLabel ?? t("confirm.ok")}
        </Button>
      </div>
    </Modal>
  );
}
