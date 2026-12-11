/** Minecraft formatted text (server MOTDs): `§` codes and JSON text components, as styled spans. */

export interface Style {
  color?: string;
  bold?: boolean;
  italic?: boolean;
  underlined?: boolean;
  strikethrough?: boolean;
  obfuscated?: boolean;
}
export interface Span extends Style {
  text: string;
}

const CODES: Record<string, string> = {
  "0": "#000000",
  "1": "#0000aa",
  "2": "#00aa00",
  "3": "#00aaaa",
  "4": "#aa0000",
  "5": "#aa00aa",
  "6": "#ffaa00",
  "7": "#aaaaaa",
  "8": "#555555",
  "9": "#5555ff",
  a: "#55ff55",
  b: "#55ffff",
  c: "#ff5555",
  d: "#ff55ff",
  e: "#ffff55",
  f: "#ffffff",
};
const NAMES: Record<string, string> = {
  black: "0",
  dark_blue: "1",
  dark_green: "2",
  dark_aqua: "3",
  dark_red: "4",
  dark_purple: "5",
  gold: "6",
  gray: "7",
  dark_gray: "8",
  blue: "9",
  green: "a",
  aqua: "b",
  red: "c",
  light_purple: "d",
  yellow: "e",
  white: "f",
};
const FLAGS: Record<string, keyof Style> = {
  k: "obfuscated",
  l: "bold",
  m: "strikethrough",
  n: "underlined",
  o: "italic",
};

/** Text with `§` codes. A color code also clears bold/italic/etc., as in the game. */
function legacy(text: string, base: Style): Span[] {
  const out: Span[] = [];
  let style: Style = { ...base };
  const parts = text.split("§");
  parts.forEach((part, i) => {
    let rest = part;
    if (i > 0 && part.length > 0) {
      const code = part[0].toLowerCase();
      rest = part.slice(1);
      if (code in CODES) style = { color: CODES[code] };
      else if (code in FLAGS) style = { ...style, [FLAGS[code]]: true };
      else if (code === "r") style = { ...base };
    }
    if (rest) out.push({ ...style, text: rest });
  });
  return out;
}

function color(c: unknown): string | undefined {
  if (typeof c !== "string") return undefined;
  if (c in NAMES) return CODES[NAMES[c]];
  return /^#[0-9a-f]{6}$/i.test(c) ? c : undefined;
}

export function motdSpans(v: unknown, base: Style = {}): Span[] {
  if (typeof v === "string") return legacy(v, base);
  if (Array.isArray(v)) return v.flatMap((x) => motdSpans(x, base));
  if (!v || typeof v !== "object") return [];
  const o = v as Record<string, unknown>;
  const style: Style = { ...base };
  const c = color(o.color);
  if (c) style.color = c;
  for (const flag of Object.values(FLAGS)) {
    if (typeof o[flag] === "boolean") style[flag] = o[flag] as never;
  }
  const own = typeof o.text === "string" ? o.text : typeof o.translate === "string" ? o.translate : "";
  const extra = Array.isArray(o.extra) ? o.extra.flatMap((x) => motdSpans(x, style)) : [];
  return [...legacy(own, style), ...extra];
}

export function motdText(v: unknown): string {
  return motdSpans(v)
    .map((s) => s.text)
    .join("");
}
