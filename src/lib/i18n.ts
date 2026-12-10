import en from "../locales/en.json";

export type MessageKey = keyof typeof en;

/** Looks up a UI string and fills `{name}` placeholders. Add a locale file to translate. */
export function t(key: MessageKey, vars: Record<string, string | number> = {}): string {
  return en[key].replace(/\{(\w+)\}/g, (m, name: string) => (name in vars ? String(vars[name]) : m));
}
