// Half-open [start, end) span of matched characters in the text.
export type Range = readonly [number, number];

export interface Match {
  score: number;
  ranges: Range[];
}

const SUBSEQUENCE_MIN = 2;
const SUBSEQUENCE_MAX = 12;
const TYPO_MIN = 4;
const TEXT_MAX = 300;
const GAP = 0.3;

const ALNUM = /[\p{L}\p{N}]/u;

// Same length as the text, so ranges of the folded text fit the original.
function fold(text: string): string {
  return Array.from(text, (char) => {
    const lower = char.toLowerCase();
    return lower.length === char.length ? lower : char;
  }).join('');
}

function isAlnum(char: string | undefined): boolean {
  return char !== undefined && ALNUM.test(char);
}

function startsWord(text: string, at: number): boolean {
  return at === 0 || !isAlnum(text[at - 1]);
}

function endsWord(text: string, end: number): boolean {
  return end >= text.length || !isAlnum(text[end]);
}

function substringMatch(word: string, text: string): Match | null {
  let best: Match | null = null;
  for (let at = text.indexOf(word); at >= 0; at = text.indexOf(word, at + 1)) {
    let score = 50;
    if (startsWord(text, at)) score += 40;
    if (at === 0) score += 10;
    if (endsWord(text, at + word.length)) score += 10;
    if (word.length === text.length) score += 30;
    if (best === null || score > best.score) best = { score, ranges: [[at, at + word.length]] };
  }
  return best;
}

function isSubsequence(word: string, text: string): boolean {
  let at = 0;
  for (const char of text) if (char === word[at] && ++at === word.length) return true;
  return false;
}

// Letters in order, preferring word starts and runs; a loose letter is neither.
function subsequenceMatch(word: string, text: string): Match | null {
  const m = word.length;
  const n = text.length;
  if (m < SUBSEQUENCE_MIN || m > SUBSEQUENCE_MAX || n > TEXT_MAX || m > n) return null;
  if (!isSubsequence(word, text)) return null;
  const start = (at: number) => (startsWord(text, at) ? 14 : 2);
  const from: number[][] = [];
  let previous: number[] = [];
  for (let i = 0; i < m; i++) {
    const current: number[] = new Array<number>(n).fill(-Infinity);
    const back: number[] = new Array<number>(n).fill(-1);
    let run = -Infinity;
    let runAt = -1;
    for (let j = 0; j < n; j++) {
      if (i > 0 && j >= 2 && (previous[j - 2] ?? -Infinity) > run) {
        run = previous[j - 2] ?? -Infinity;
        runAt = j - 2;
      }
      run -= GAP;
      if (text[j] !== word[i]) continue;
      if (i === 0) {
        current[j] = start(j);
        continue;
      }
      const joined = (previous[j - 1] ?? -Infinity) + 10 + start(j);
      const gapped = run + start(j);
      if (joined >= gapped) {
        current[j] = joined;
        back[j] = j - 1;
      } else {
        current[j] = gapped;
        back[j] = runAt;
      }
    }
    from.push(back);
    previous = current;
  }
  let end = -1;
  let top = -Infinity;
  previous.forEach((score, at) => {
    if (score > top) {
      top = score;
      end = at;
    }
  });
  if (end < 0) return null;
  const at: number[] = [];
  for (let i = m - 1, j = end; i >= 0; i--) {
    at.unshift(j);
    j = from[i]?.[j] ?? -1;
  }
  let loose = 0;
  at.forEach((position, i) => {
    if (!startsWord(text, position) && at[i - 1] !== position - 1) loose++;
  });
  if (loose > Math.floor(m / 3)) return null;
  return { score: 10 + top, ranges: mergeRanges(at.map((position) => [position, position + 1])) };
}

// One substituted or two swapped letters; no letter may be missing or extra.
function oneTypo(word: string, token: string): boolean {
  if (word.length !== token.length) return false;
  let first = -1;
  for (let at = 0; at < word.length; at++) {
    if (word[at] === token[at]) continue;
    if (first < 0) {
      first = at;
      continue;
    }
    const swapped = at === first + 1 && word[first] === token[at] && word[at] === token[first];
    return swapped && word.slice(at + 1) === token.slice(at + 1);
  }
  return first >= 0;
}

function typoMatch(word: string, text: string): Match | null {
  if (word.length < TYPO_MIN) return null;
  for (const token of text.matchAll(/[\p{L}\p{N}]+/gu)) {
    if (token[0].length >= word.length && oneTypo(word, token[0].slice(0, word.length))) {
      const at = token.index;
      return { score: 30 + (at === 0 ? 5 : 0), ranges: [[at, at + word.length]] };
    }
  }
  return null;
}

export function mergeRanges(ranges: readonly Range[]): Range[] {
  const merged: [number, number][] = [];
  for (const [start, end] of [...ranges].sort((a, b) => a[0] - b[0])) {
    const last = merged.at(-1);
    if (last && start <= last[1]) last[1] = Math.max(last[1], end);
    else merged.push([start, end]);
  }
  return merged;
}

// How well one word is found in the text; a word is lowercase, the text any case.
export function matchWord(word: string, text: string): Match | null {
  if (word === '') return null;
  const lower = fold(text);
  const found = [
    substringMatch(word, lower),
    subsequenceMatch(word, lower),
    typoMatch(word, lower),
  ].filter((match) => match !== null);
  let best: Match | null = null;
  for (const match of found) if (best === null || match.score > best.score) best = match;
  return best && { ...best, score: best.score - Math.min(text.length, 100) * 0.2 };
}

// Every word found in the text, in any order; null when one is missing.
export function matchWords(words: readonly string[], text: string): Match | null {
  const ranges: Range[] = [];
  let score = 0;
  for (const word of words) {
    const match = matchWord(word, text);
    if (!match) return null;
    score += match.score;
    ranges.push(...match.ranges);
  }
  return { score, ranges: mergeRanges(ranges) };
}

// A number alone finds a key: `42` and `0042` find `ARC-0042`.
export function keyNumberMatch(word: string, key: string): Match | null {
  const digits = /\d+$/.exec(key);
  if (!digits || !/^\d+$/.test(word)) return null;
  const wanted = word.replace(/^0+/, '');
  const own = digits[0].replace(/^0+/, '');
  if (wanted === '' || wanted !== own) return null;
  const end = key.length;
  return { score: 200, ranges: [[end - own.length, end]] };
}
