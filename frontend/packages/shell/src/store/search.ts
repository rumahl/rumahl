import type {StoreAppEntry} from "./sources";

function normalize(value: string): string {
  return value
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, " ")
    .trim();
}

function wordList(value: string): string[] {
  return [...new Set(normalize(value).split(" ").filter(Boolean))];
}

function compact(value: string): string {
  return normalize(value).replace(/ /g, "");
}

function withinDistance(left: string, right: string, limit: number): boolean {
  if (Math.abs(left.length - right.length) > limit) return false;
  let previous = Array.from({length: right.length + 1}, (_, index) => index);
  for (let row = 1; row <= left.length; row += 1) {
    const current = [row];
    let rowBest = row;
    for (let column = 1; column <= right.length; column += 1) {
      const cost = left[row - 1]! === right[column - 1]! ? 0 : 1;
      const distance = Math.min(previous[column]! + 1, current[column - 1]! + 1, previous[column - 1]! + cost);
      current.push(distance);
      if (distance < rowBest) rowBest = distance;
    }
    if (rowBest > limit) return false;
    previous = current;
  }
  return previous[right.length]! <= limit;
}

function subsequence(needle: string, haystack: string): boolean {
  if (!needle) return true;
  let index = 0;
  for (const character of haystack) {
    if (character === needle[index]!) index += 1;
    if (index === needle.length) return true;
  }
  return false;
}

function wordScore(term: string, word: string): number {
  if (word === term) return 14;
  if (word.startsWith(term)) return 12;
  if (term.length >= 2 && word.includes(term)) return 9;
  if (term.length < 4) return 0;
  const limit = term.length >= 7 ? 2 : 1;
  if (withinDistance(term, word, limit)) return 7;
  if (word.length >= term.length && subsequence(term, word)) return 4;
  return 0;
}

interface SearchField {
  words: string[];
  compact: string;
  weight: number;
}

function appFields(app: StoreAppEntry): SearchField[] {
  const sources: Array<[string, number]> = [
    [app.title, 5],
    [app.searchTags.join(" "), 4],
    [app.categories.join(" "), 3],
    [app.summary, 2],
    [app.description ?? "", 1],
    [app.publisher, 1],
    [app.id, 1],
  ];
  return sources.map(([value, weight]) => ({
    words: wordList(value),
    compact: compact(value),
    weight,
  }));
}

/**
 * Typo-tolerant store search for the OS app directory. It matches exact words,
 * prefixes, substrings, concatenated words, missing letters and small typos.
 */
export function searchStoreApps(apps: readonly StoreAppEntry[], query: string): StoreAppEntry[] {
  const normalized = normalize(query);
  if (!normalized) return [...apps];
  const terms = [...new Set(normalized.split(" ").filter(Boolean))].slice(0, 8);
  const compactQuery = normalized.replace(/ /g, "");
  const scored: Array<{app: StoreAppEntry; score: number}> = [];

  for (const app of apps) {
    const fields = appFields(app);
    let score = 0;
    let matched = true;
    for (const term of terms) {
      let best = 0;
      for (const field of fields) {
        for (const word of field.words) {
          const value = wordScore(term, word) * field.weight;
          if (value > best) best = value;
        }
        if (term.length >= 3 && field.weight >= 4 && field.compact.includes(term)) {
          const value = 8 * field.weight;
          if (value > best) best = value;
        }
        if (term.length >= 4 && field.weight >= 5 && subsequence(term, field.compact)) {
          const value = 5 * field.weight;
          if (value > best) best = value;
        }
      }
      if (best === 0) {
        matched = false;
        break;
      }
      score += best;
    }
    if (!matched) continue;

    const title = normalize(app.title);
    const tags = app.searchTags.map(normalize);
    if (title === normalized) score += 120;
    else if (title.startsWith(normalized)) score += 70;
    else if (title.includes(normalized)) score += 45;
    if (compactQuery && compact(app.title).includes(compactQuery)) score += 25;
    if (tags.some((tag) => tag === normalized)) score += 40;
    else if (tags.some((tag) => tag.includes(normalized))) score += 20;
    if (app.signed) score += 4;
    if (app.featured) score += 3;
    scored.push({app, score});
  }

  return scored
    .sort((left, right) => right.score - left.score || left.app.title.localeCompare(right.app.title, "en"))
    .map((entry) => entry.app);
}
