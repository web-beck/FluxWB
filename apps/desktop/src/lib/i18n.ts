import en from "../locales/en.json";

export type MessageKey = keyof typeof en;

/** Looks up a UI string and fills `{name}` placeholders. Add a locale file to translate. */
export function t(key: MessageKey, vars: Record<string, string | number> = {}): string {
  // A missing string shows its key rather than taking the whole screen down.
  return (en[key] ?? key).replace(/\{(\w+)\}/g, (m, name: string) => (name in vars ? String(vars[name]) : m));
}

/** Short counts like 1.2M, in the user's locale. */
export const compact = new Intl.NumberFormat(undefined, { notation: "compact" });

/** File sizes like "12.3 MB". */
export function formatBytes(n: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return `${i === 0 ? n : n.toFixed(n < 10 ? 1 : 0)} ${units[i]}`;
}
