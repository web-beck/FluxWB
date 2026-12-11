import { test } from "node:test";
import assert from "node:assert/strict";
import { ago, formatPlaytime } from "./time.ts";

test("playtime and relative times", () => {
  assert.equal(formatPlaytime(30), "< 1m");
  assert.equal(formatPlaytime(45 * 60), "45m");
  assert.equal(formatPlaytime(3 * 3600 + 20 * 60 + 5), "3h 20m");
  const now = 1_000_000_000;
  assert.match(ago(now - 2 * 86_400, now), /2 days ago/);
  assert.match(ago(now - 10, now), /now/);
});
