import type { Hit, SourceKind } from "./api.ts";

/** A search result, plus the other sources the same project was found on. */
export type MergedHit = Hit & { alsoOn: SourceKind[] };

const norm = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

/** Slug and name, the parts that must match for two results to be one project. */
const keys = (h: Hit) => [`s:${norm(h.slug)}`, `t:${norm(h.title)}`].filter((k) => k.length > 2);

/** Usernames differ a little between sites ("jellysquid3" / "JellySquid"). */
function sameAuthor(a: string, b: string): boolean {
  const [x, y] = [norm(a), norm(b)];
  if (!x || !y) return false;
  return x === y || (Math.min(x.length, y.length) >= 4 && (x.startsWith(y) || y.startsWith(x)));
}

/**
 * Interleaves result lists (one per source) and folds the same project from different
 * sources (same author, and same slug or name) into one card. The `prefer` source's
 * copy is kept, at the place the first copy was found. Lists only grow at the end
 * (infinite scroll), so earlier cards keep their place.
 */
export function mergeHits(lists: Hit[][], prefer: SourceKind): MergedHit[] {
  const out: MergedHit[] = [];
  const at = new Map<string, number[]>();
  const longest = Math.max(0, ...lists.map((l) => l.length));
  for (let i = 0; i < longest; i++) {
    for (const list of lists) {
      const h = list[i];
      if (!h) continue;
      const ks = keys(h);
      // A copy from the same source is a different project that shares a name.
      const n = ks
        .flatMap((k) => at.get(k) ?? [])
        .find((j) => {
          const c = out[j];
          return c && c.source !== h.source && !c.alsoOn.includes(h.source) && sameAuthor(c.author, h.author);
        });
      const cur = n === undefined ? undefined : out[n];
      if (n === undefined || !cur) {
        const pos = out.push({ ...h, alsoOn: [] }) - 1;
        for (const k of ks) at.set(k, [...(at.get(k) ?? []), pos]);
        continue;
      }
      const keep = h.source === prefer ? h : cur;
      const other = keep === h ? cur.source : h.source;
      out[n] = { ...keep, alsoOn: [...cur.alsoOn, other].filter((s) => s !== keep.source) };
      for (const k of ks) at.set(k, [...(at.get(k) ?? []), n]);
    }
  }
  return out;
}
