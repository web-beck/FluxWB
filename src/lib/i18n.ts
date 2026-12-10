import en from "../locales/en.json";

export type MessageKey = keyof typeof en;

/** Looks up a UI string and fills `{name}` placeholders. Add a locale file to translate. */
export function t(key: MessageKey, vars: Record<string, string | number> = {}): string {
  // A missing string shows its key rather than taking the whole screen down.
  return (en[key] ?? key).replace(/\{(\w+)\}/g, (m, name: string) => (name in vars ? String(vars[name]) : m));
}

/** Short counts like 1.2M, in the user's locale. */
export const compact = new Intl.NumberFormat(undefined, { notation: "compact" });
