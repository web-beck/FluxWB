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
