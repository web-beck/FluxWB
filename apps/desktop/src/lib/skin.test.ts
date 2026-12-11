import { test } from "node:test";
import assert from "node:assert/strict";
import { FACES, PARTS, convertArms, faceRect, locate, mirrorPixel, template } from "./skinmap.ts";
import { extractPalette, fillRegion, getPx, line, rectOutline, setPx, shade } from "./skinpaint.ts";

for (const model of ["classic", "slim"] as const) {
  test(`${model}: faces fit the texture without overlapping`, () => {
    const used = new Set<number>();
    for (const part of PARTS)
      for (const layer of ["base", "overlay"] as const)
        for (const face of FACES) {
          const r = faceRect(part, layer, face, model);
          for (let y = r.y; y < r.y + r.h; y++)
            for (let x = r.x; x < r.x + r.w; x++) {
              assert.ok(x < 64 && y < 64, `${part} ${face} off the texture`);
              assert.ok(!used.has(y * 64 + x), `${part} ${layer} ${face} overlaps at ${x},${y}`);
              used.add(y * 64 + x);
            }
        }
  });

  test(`${model}: mirroring twice comes back`, () => {
    for (let y = 0; y < 64; y++)
      for (let x = 0; x < 64; x++) {
        const m = mirrorPixel(x, y, model);
        if (!m) continue;
        assert.deepEqual(mirrorPixel(m[0], m[1], model), [x, y]);
      }
  });
}

test("mirror maps the right arm to the left arm, flipped", () => {
  // Classic right arm front is x 44..47, y 20..31; left arm front is x 36..39, y 52..63.
  assert.deepEqual(mirrorPixel(44, 20, "classic"), [39, 52]);
  assert.equal(locate(39, 52, "classic")?.part, "leftArm");
  // The right side of the right arm becomes the left side of the left arm.
  assert.equal(locate(...(mirrorPixel(40, 22, "classic") as [number, number]), "classic")?.face, "left");
  // The face mirrors onto itself.
  assert.deepEqual(mirrorPixel(8, 8, "classic"), [15, 8]);
});

test("arms convert between classic and slim", () => {
  const px = template("outline", "classic");
  setPx(px, 44, 25, [255, 0, 0, 255]); // first column of the right arm front
  setPx(px, 47, 25, [0, 255, 0, 255]); // last column
  const slim = convertArms(px, "classic", "slim");
  assert.deepEqual(getPx(slim, 44, 25), [255, 0, 0, 255]);
  assert.deepEqual(getPx(slim, 46, 25), [0, 255, 0, 255]);
  // The slim back face starts one column earlier; the freed column is empty.
  assert.equal(getPx(slim, 54, 25)[3], 0);
  const back = convertArms(slim, "slim", "classic");
  assert.deepEqual(getPx(back, 44, 25), [255, 0, 0, 255]);
  assert.deepEqual(getPx(back, 47, 25), [0, 255, 0, 255]);
  assert.equal(getPx(back, 54, 25)[3], 255);
});

test("fill stays inside one face", () => {
  const px = template("blank", "classic");
  const filled = fillRegion(px, 10, 10, "classic"); // the face is one flat color
  assert.equal(filled.length, 64);
  assert.ok(filled.every(([x, y]) => x >= 8 && x < 16 && y >= 8 && y < 16));
  assert.deepEqual(fillRegion(px, 60, 4, "classic"), [], "unused area");
});

test("lines, rectangles, shading and palettes", () => {
  assert.deepEqual(line(0, 0, 3, 1), [
    [0, 0],
    [1, 0],
    [2, 1],
    [3, 1],
  ]);
  assert.equal(rectOutline(0, 0, 2, 2).length, 8);
  assert.equal(rectOutline(5, 5, 5, 5).length, 1);
  assert.deepEqual(shade([100, 100, 100, 255], 0.5), [178, 178, 178, 255]);
  assert.deepEqual(shade([100, 100, 100, 255], -0.5), [50, 50, 50, 255]);
  const palette = extractPalette(template("outline", "classic"));
  assert.deepEqual(palette, ["#46464e", "#ececf0"]);
});
