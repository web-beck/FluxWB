import { test } from "node:test";
import assert from "node:assert/strict";
import { motdSpans, motdText } from "./motd.ts";

test("§ codes, where a color resets the formatting", () => {
  assert.deepEqual(motdSpans("§l§c§lHi§r there§aX"), [
    { color: "#ff5555", bold: true, text: "Hi" },
    { text: " there" },
    { color: "#55ff55", text: "X" },
  ]);
});

test("JSON text components with inherited styles", () => {
  const spans = motdSpans({ text: "A", color: "gold", extra: [{ text: "B", bold: true }, "§9C"] });
  assert.deepEqual(spans, [
    { color: "#ffaa00", text: "A" },
    { color: "#ffaa00", bold: true, text: "B" },
    { color: "#5555ff", text: "C" },
  ]);
  assert.equal(motdText(["x", { text: "y" }]), "xy");
});

test("colors that aren't plain names or #rrggbb are dropped", () => {
  assert.deepEqual(motdSpans({ text: "z", color: "red;background:url(x)" }), [{ text: "z" }]);
});
