// Custom colors over the theme. Keys match COLOR_KEYS in src-tauri/src/settings.rs.
export const COLOR_KEYS = ["accent", "bg", "surface", "raised", "line", "fg", "muted", "danger"] as const;
export type ColorKey = (typeof COLOR_KEYS)[number];

/** Dark or white text, whichever reads better on `hex` (#rrggbb). */
export function textOn(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  const luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  // Contrast against black is (L+0.05)/0.05, against white 1.05/(L+0.05); they meet at ~0.179.
  return luminance > 0.179 ? "#14110c" : "#ffffff";
}

/** Sets the custom colors on the page, clearing any that were removed. */
export function applyColors(colors: Partial<Record<ColorKey, string>>) {
  const style = document.documentElement.style;
  for (const key of COLOR_KEYS) {
    const value = colors[key];
    if (value) style.setProperty(`--${key}`, value);
    else style.removeProperty(`--${key}`);
  }
  if (colors.accent) style.setProperty("--accent-fg", textOn(colors.accent));
  else style.removeProperty("--accent-fg");
}

/** The theme's own value for a color, ignoring custom colors. */
export function themeColor(theme: string, key: ColorKey): string {
  const probe = document.createElement("div");
  probe.dataset.theme = theme;
  document.body.append(probe);
  const value = getComputedStyle(probe).getPropertyValue(`--${key}`).trim();
  probe.remove();
  return value;
}
