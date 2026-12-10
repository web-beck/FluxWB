import { t } from "../lib/i18n";
import type { ButtonHTMLAttributes, ReactNode } from "react";

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & { variant?: "primary" | "secondary" | "danger" };

const VARIANTS = {
  primary: "bg-accent font-medium text-accent-fg hover:brightness-110",
  secondary: "border border-line hover:bg-raised",
  danger: "border border-line text-danger hover:bg-raised",
};

export function Button({ variant = "secondary", className = "", type = "button", ...props }: ButtonProps) {
  return (
    <button
      type={type}
      className={`rounded-md px-3 py-1.5 text-sm disabled:pointer-events-none disabled:opacity-40 ${VARIANTS[variant]} ${className}`}
      {...props}
    />
  );
}

export function ErrorText({ children }: { children: ReactNode }) {
  return (
    <p role="alert" className="text-xs text-danger">
      {children}
    </p>
  );
}

export function IconButton({ label, className = "", ...props }: ButtonProps & { label: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      className={`grid size-8 place-items-center rounded-md text-muted hover:bg-raised hover:text-fg [&>svg]:size-4 ${className}`}
      {...props}
    />
  );
}

export function Switch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: () => void;
  label: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={onChange}
      className={`relative h-5 w-9 rounded-full transition-colors ${checked ? "bg-accent" : "bg-line"}`}
    >
      <span
        className={`absolute top-0.5 left-0.5 size-4 rounded-full bg-white shadow transition-transform ${checked ? "translate-x-4" : ""}`}
      />
    </button>
  );
}

export function Progress({
  done,
  total,
  label,
  onCancel,
}: {
  done: number;
  total: number;
  label: string;
  onCancel?: () => void;
}) {
  const pct = total > 0 ? Math.round((done / total) * 100) : null;
  return (
    <div className="flex items-center gap-3 text-xs text-muted">
      <div
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={pct ?? undefined}
        className="h-1.5 w-40 shrink-0 overflow-hidden rounded-full bg-raised"
      >
        <div
          className={`h-full rounded-full bg-accent ${pct === null ? "w-1/3 animate-pulse" : "transition-[width]"}`}
          style={pct === null ? undefined : { width: `${pct}%` }}
        />
      </div>
      <span className="min-w-0 truncate">
        {total > 0 && `${done}/${total} · `}
        {label}
      </span>
      {onCancel && (
        <button type="button" onClick={onCancel} className="ml-auto shrink-0 hover:text-fg">
          {t("action.cancel")}
        </button>
      )}
    </div>
  );
}

export const inputClass =
  "w-full rounded-md border border-line bg-bg px-3 py-1.5 text-sm placeholder:text-muted disabled:opacity-50";

export function InstanceIcon({
  name,
  url,
  size = "size-9",
}: {
  name: string;
  url: string | null;
  size?: string;
}) {
  if (url) return <img src={url} alt="" className={`${size} shrink-0 rounded-lg object-cover`} />;
  return (
    <span
      aria-hidden
      className={`${size} grid shrink-0 place-items-center rounded-lg bg-raised text-sm font-semibold text-muted`}
    >
      {name.trim().charAt(0).toUpperCase() || "?"}
    </span>
  );
}
