import { test } from "node:test";
import assert from "node:assert/strict";
import type { Hit } from "./api.ts";
import { mergeHits } from "./merge.ts";

const hit = (source: Hit["source"], id: string, title: string, author: string, slug = id): Hit => ({
  source,
  id,
  slug,
  title,
  description: "",
  author,
  iconUrl: null,
  downloads: 0,
  follows: null,
  categories: [],
  clientOnly: false,
  url: "",
  kind: "mod",
});

test("folds the same project from two sources, keeping the preferred copy in place", () => {
  const mr = [
    hit("modrinth", "AANobbMI", "Sodium", "jellysquid3", "sodium"),
    hit("modrinth", "m2", "Other", "x"),
  ];
  const cf = [
    hit("curseforge", "394468", "Sodium", "JellySquid3", "sodium"),
    hit("curseforge", "c2", "Zed", "y"),
  ];
  const got = mergeHits([mr, cf], "modrinth");
  assert.deepEqual(
    got.map((h) => [h.source, h.title, h.alsoOn]),
    [
      ["modrinth", "Sodium", ["curseforge"]],
      ["modrinth", "Other", []],
      ["curseforge", "Zed", []],
    ],
  );
  assert.equal(mergeHits([mr, cf], "curseforge")[0]?.source, "curseforge");
  assert.deepEqual(mergeHits([mr, cf], "curseforge")[0]?.alsoOn, ["modrinth"]);
});

test("matches by name when slugs differ, but never across authors or within one source", () => {
  const mr = [hit("modrinth", "a", "Mod Menu", "Prospector", "modmenu")];
  const cf = [hit("curseforge", "b", "Mod Menu", "prospector", "mod-menu-fabric")];
  assert.equal(mergeHits([mr, cf], "modrinth").length, 1);
  const other = [hit("curseforge", "c", "Mod Menu", "someone-else")];
  assert.equal(mergeHits([mr, other], "modrinth").length, 2);
  // Slightly different usernames on each site still match; short ones must be exact.
  const sodium = [hit("curseforge", "1", "Sodium", "JellySquid", "sodium")];
  assert.equal(mergeHits([[hit("modrinth", "2", "Sodium", "jellysquid3")], sodium], "modrinth").length, 1);
  assert.equal(
    mergeHits([[hit("modrinth", "3", "X Mod", "abc")], [hit("curseforge", "4", "X Mod", "abcd")]], "modrinth")
      .length,
    2,
  );
  const twins = [hit("modrinth", "a", "Same", "z"), hit("modrinth", "b", "Same", "z", "same-2")];
  assert.equal(mergeHits([twins], "modrinth").length, 2);
});

test("a duplicate found on a later page still folds into the earlier card", () => {
  const mr = [hit("modrinth", "a", "A", "p"), hit("modrinth", "b", "B", "p")];
  const cf = [hit("curseforge", "x", "X", "q"), hit("curseforge", "1", "A", "p", "a")];
  const got = mergeHits([mr, cf], "modrinth");
  assert.deepEqual(
    got.map((h) => h.id),
    ["a", "x", "b"],
  );
  assert.deepEqual(got[0]?.alsoOn, ["curseforge"]);
});
