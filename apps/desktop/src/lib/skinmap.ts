// Where each body part's faces sit on a 64×64 skin texture, and the edits that depend on it:
// mirroring between sides, classic ↔ slim arms, and starter templates.
import type { SkinModel } from "./api.ts";

export const PARTS = ["head", "body", "rightArm", "leftArm", "rightLeg", "leftLeg"] as const;
export type Part = (typeof PARTS)[number];
export type Layer = "base" | "overlay";
export const FACES = ["top", "bottom", "right", "front", "left", "back"] as const;
export type Face = (typeof FACES)[number];
/** Mirror groups: arms and legs swap sides, the head and body mirror onto themselves. */
export type MirrorGroup = "head" | "body" | "arms" | "legs";

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface Spot {
  part: Part;
  layer: Layer;
  face: Face;
  /** Position within the face. */
  fx: number;
  fy: number;
}

const ORIGINS: Record<Part, Record<Layer, [number, number]>> = {
  head: { base: [0, 0], overlay: [32, 0] },
  body: { base: [16, 16], overlay: [16, 32] },
  rightArm: { base: [40, 16], overlay: [40, 32] },
  leftArm: { base: [32, 48], overlay: [48, 48] },
  rightLeg: { base: [0, 16], overlay: [0, 32] },
  leftLeg: { base: [16, 48], overlay: [0, 48] },
};

/** Width, height and depth of a part's box. */
export function size(part: Part, model: SkinModel): [number, number, number] {
  if (part === "head") return [8, 8, 8];
  if (part === "body") return [8, 12, 4];
  if (part === "rightArm" || part === "leftArm") return [model === "slim" ? 3 : 4, 12, 4];
  return [4, 12, 4];
}

/** Where one face of a part sits on the texture (the game's box UV layout). */
export function faceRect(part: Part, layer: Layer, face: Face, model: SkinModel): Rect {
  const [u, v] = ORIGINS[part][layer];
  const [w, h, d] = size(part, model);
  switch (face) {
    case "top":
      return { x: u + d, y: v, w, h: d };
    case "bottom":
      return { x: u + d + w, y: v, w, h: d };
    case "right":
      return { x: u, y: v + d, w: d, h };
    case "front":
      return { x: u + d, y: v + d, w, h };
    case "left":
      return { x: u + d + w, y: v + d, w: d, h };
    case "back":
      return { x: u + 2 * d + w, y: v + d, w, h };
  }
}

const LOOKUP: Record<SkinModel, (Spot | null)[]> = { classic: build("classic"), slim: build("slim") };

function build(model: SkinModel): (Spot | null)[] {
  const map: (Spot | null)[] = new Array<Spot | null>(64 * 64).fill(null);
  for (const part of PARTS)
    for (const layer of ["base", "overlay"] as const)
      for (const face of FACES) {
        const r = faceRect(part, layer, face, model);
        for (let fy = 0; fy < r.h; fy++)
          for (let fx = 0; fx < r.w; fx++) map[(r.y + fy) * 64 + r.x + fx] = { part, layer, face, fx, fy };
      }
  return map;
}

/** Which face pixel a texture pixel is, or null for the unused areas. */
export function locate(x: number, y: number, model: SkinModel): Spot | null {
  if (x < 0 || y < 0 || x > 63 || y > 63) return null;
  return LOOKUP[model][y * 64 + x];
}

export function pixelOf(s: Spot, model: SkinModel): [number, number] {
  const r = faceRect(s.part, s.layer, s.face, model);
  return [r.x + s.fx, r.y + s.fy];
}

export function groupOf(part: Part): MirrorGroup {
  if (part === "head" || part === "body") return part;
  return part.endsWith("Arm") ? "arms" : "legs";
}

const OTHER_SIDE: Record<Part, Part> = {
  head: "head",
  body: "body",
  rightArm: "leftArm",
  leftArm: "rightArm",
  rightLeg: "leftLeg",
  leftLeg: "rightLeg",
};

/**
 * The pixel that mirrors (x, y) across the player's middle: the same spot on the other arm or leg,
 * or the other half of the head or body. A mirror image flips every face sideways and swaps
 * the left and right faces.
 */
export function mirrorPixel(x: number, y: number, model: SkinModel): [number, number] | null {
  const s = locate(x, y, model);
  if (!s) return null;
  const face: Face = s.face === "right" ? "left" : s.face === "left" ? "right" : s.face;
  const r = faceRect(s.part, s.layer, s.face, model);
  return pixelOf({ part: OTHER_SIDE[s.part], layer: s.layer, face, fx: r.w - 1 - s.fx, fy: s.fy }, model);
}

/** True for pixels the game always draws opaque (the base layer). */
export function isBase(x: number, y: number, model: SkinModel): boolean {
  return locate(x, y, model)?.layer === "base";
}

/**
 * Converts the arms between 4px (classic) and 3px (slim). Going slim drops the second column of
 * the front, back, top and bottom faces; going classic doubles the middle column back in.
 */
export function convertArms(px: Uint8ClampedArray, from: SkinModel, to: SkinModel): Uint8ClampedArray {
  const out = new Uint8ClampedArray(px);
  if (from === to) return out;
  const columns = to === "slim" ? [0, 2, 3] : [0, 1, 1, 2];
  for (const part of ["rightArm", "leftArm"] as const)
    for (const layer of ["base", "overlay"] as const) {
      const [u, v] = ORIGINS[part][layer];
      for (let y = v; y < v + 16; y++)
        for (let x = u; x < u + 16; x++) out.fill(0, (y * 64 + x) * 4, (y * 64 + x) * 4 + 4);
      for (const face of FACES) {
        const src = faceRect(part, layer, face, from);
        const dst = faceRect(part, layer, face, to);
        const sideways = face === "right" || face === "left";
        for (let fy = 0; fy < dst.h; fy++)
          for (let fx = 0; fx < dst.w; fx++) {
            const sx = src.x + (sideways ? fx : columns[fx]);
            const i = ((src.y + fy) * 64 + sx) * 4;
            out.set(px.subarray(i, i + 4), ((dst.y + fy) * 64 + dst.x + fx) * 4);
          }
      }
    }
  return out;
}

export type Template = "blank" | "outline";

/** Starter textures: a plain mannequin, or every face outlined to show the layout. */
export function template(kind: Template, model: SkinModel): Uint8ClampedArray {
  const px = new Uint8ClampedArray(64 * 64 * 4);
  const tone: Record<Part, [number, number, number]> = {
    head: [214, 178, 148],
    body: [96, 140, 196],
    rightArm: [214, 178, 148],
    leftArm: [214, 178, 148],
    rightLeg: [70, 78, 120],
    leftLeg: [70, 78, 120],
  };
  const light: Record<Face, number> = {
    top: 1.1,
    bottom: 0.75,
    front: 1,
    back: 0.85,
    right: 0.92,
    left: 0.92,
  };
  for (const part of PARTS)
    for (const face of FACES) {
      const r = faceRect(part, "base", face, model);
      for (let fy = 0; fy < r.h; fy++)
        for (let fx = 0; fx < r.w; fx++) {
          const edge = fx === 0 || fy === 0 || fx === r.w - 1 || fy === r.h - 1;
          const rgb: number[] =
            kind === "outline"
              ? edge
                ? [70, 70, 78]
                : [236, 236, 240]
              : tone[part].map((c) => c * light[face]);
          px.set([...rgb, 255], ((r.y + fy) * 64 + r.x + fx) * 4);
        }
    }
  return px;
}
