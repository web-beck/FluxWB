import { test } from "node:test";
import assert from "node:assert/strict";
import { textOn } from "./colors.ts";

test("text color picks the readable one", () => {
  assert.equal(textOn("#f0a43a"), "#14110c"); // the default amber accent
  assert.equal(textOn("#ffffff"), "#14110c");
  assert.equal(textOn("#000000"), "#ffffff");
  assert.equal(textOn("#2563eb"), "#ffffff"); // a strong blue
  assert.equal(textOn("#22c55e"), "#14110c"); // a light green
});
