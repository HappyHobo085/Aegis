// Design notes: src/DESIGN-NOTES.md § lib/fuzzySearch.ts
export interface FuzzyResult {
  score: number;
  matches: number[];
}

export function fuzzyMatch(query: string, target: string): FuzzyResult | null {
  if (query.length === 0) {
    return { score: 0, matches: [] };
  }

  const q = query.toLowerCase();
  const t = target.toLowerCase();

  if (t === q) {
    return { score: 100, matches: Array.from({ length: target.length }, (_, i) => i) };
  }

  if (t.startsWith(q)) {
    return { score: 80, matches: Array.from({ length: q.length }, (_, i) => i) };
  }

  const idx = t.indexOf(q);
  if (idx !== -1) {
    return {
      score: 60,
      matches: Array.from({ length: q.length }, (_, i) => idx + i),
    };
  }

  const matches: number[] = [];
  let ti = 0;
  for (let qi = 0; qi < q.length; qi++) {
    const ch = q[qi];
    while (ti < t.length) {
      if (t[ti] === ch) {
        matches.push(ti);
        ti++;
        break;
      }
      ti++;
    }
    if (matches.length <= qi) {
      return null;
    }
  }

  const score = Math.round((40 * matches.length) / t.length);
  return { score: Math.max(1, score), matches };
}

export interface RankedItem<T> {
  item: T;
  score: number;
  matches: number[];
}

export function rankResults<T>(
  query: string,
  items: T[],
  keyFn: (item: T) => string,
): Array<RankedItem<T>> {
  const results: RankedItem<T>[] = [];
  for (const item of items) {
    const result = fuzzyMatch(query, keyFn(item));
    if (result !== null) {
      results.push({ item, score: result.score, matches: result.matches });
    }
  }
  results.sort((a, b) => b.score - a.score);
  return results;
}
