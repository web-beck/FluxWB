// Pixel operations on a 64×64 RGBA skin texture.
import type { SkinModel } from "./api.ts";
import { faceRect, locate } from "./skinmap.ts";

export type Rgba = [number, number, number, number];

export function getPx(px: Uint8ClampedArray, x: number, y: number): Rgba {
  const i = (y * 64 + x) * 4;
  return [px[i], px[i + 1], px[i + 2], px[i + 3]];
}

export function setPx(px: Uint8ClampedArray, x: number, y: number, c: Rgba) {
  px.set(c, (y * 64 + x) * 4);
}

export function hexToRgba(hex: string): Rgba {
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).concat(255) as Rgba;
}

export function rgbaToHex([r, g, b]: Rgba): string {
  return `#${[r, g, b].map((c) => c.toString(16).padStart(2, "0")).join("")}`;
}

/** Points on a line, both ends included (Bresenham). */
export function line(x0: number, y0: number, x1: number, y1: number): [number, number][] {
  const out: [number, number][] = [];
  const dx = Math.abs(x1 - x0);
  const dy = -Math.abs(y1 - y0);
  const sx = x0 < x1 ? 1 : -1;
  const sy = y0 < y1 ? 1 : -1;
  let err = dx + dy;
  for (;;) {
    out.push([x0, y0]);
    if (x0 === x1 && y0 === y1) return out;
    const e2 = 2 * err;
    if (e2 >= dy) {
      err += dy;
      x0 += sx;
    }
    if (e2 <= dx) {
      err += dx;
      y0 += sy;
    }
  }
}

/** The outline of a rectangle between two corners. */
export function rectOutline(x0: number, y0: number, x1: number, y1: number): [number, number][] {
  const [l, r, t, b] = [Math.min(x0, x1), Math.max(x0, x1), Math.min(y0, y1), Math.max(y0, y1)];
  const out: [number, number][] = [];
  for (let x = l; x <= r; x++) out.push([x, t], ...(b > t ? [[x, b] as [number, number]] : []));
  for (let y = t + 1; y < b; y++) out.push([l, y], ...(r > l ? [[r, y] as [number, number]] : []));
  return out;
}

/** Same-colored pixels connected to (x, y), kept inside the face it's on. */
export function fillRegion(
  px: Uint8ClampedArray,
  x: number,
  y: number,
  model: SkinModel,
): [number, number][] {
  const spot = locate(x, y, model);
  if (!spot) return [];
  const r = faceRect(spot.part, spot.layer, spot.face, model);
  const target = getPx(px, x, y).join();
  const seen = new Set<number>();
  const out: [number, number][] = [];
  const stack: [number, number][] = [[x, y]];
  while (stack.length) {
    const [cx, cy] = stack.pop() as [number, number];
    if (cx < r.x || cy < r.y || cx >= r.x + r.w || cy >= r.y + r.h) continue;
    const k = cy * 64 + cx;
    if (seen.has(k) || getPx(px, cx, cy).join() !== target) continue;
    seen.add(k);
    out.push([cx, cy]);
    stack.push([cx + 1, cy], [cx - 1, cy], [cx, cy + 1], [cx, cy - 1]);
  }
  return out;
}

/** Moves a color toward white (amount > 0) or black (amount < 0); alpha is kept. */
export function shade([r, g, b, a]: Rgba, amount: number): Rgba {
  const to = amount > 0 ? 255 : 0;
  const k = Math.abs(amount);
  return [r + (to - r) * k, g + (to - g) * k, b + (to - b) * k, a].map(Math.round) as Rgba;
}

/** A small random brightness change, for texture. `random` is in [0, 1). */
export function noise(c: Rgba, random: number): Rgba {
  return shade(c, (random - 0.5) * 0.24);
}

/** The most used opaque colors, most used first. */
export function extractPalette(px: Uint8ClampedArray, max = 16): string[] {
  const counts = new Map<string, number>();
  for (let i = 0; i < px.length; i += 4) {
    if (px[i + 3] === 0) continue;
    const hex = rgbaToHex([px[i], px[i + 1], px[i + 2], 255]);
    counts.set(hex, (counts.get(hex) ?? 0) + 1);
  }
  return [...counts.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, max)
    .map(([hex]) => hex);
}
