export type Span = readonly [start: number, end: number];

// The text in lower case, with the index in the text each lower case unit came from.
function folded(text: string): { lower: string; origin: number[] } {
  let lower = '';
  const origin: number[] = [];
  for (let at = 0; at < text.length;) {
    const char = String.fromCodePoint(text.codePointAt(at) ?? 0);
    const small = char.toLowerCase();
    origin.push(...new Array<number>(small.length).fill(at));
    lower += small;
    at += char.length;
  }
  return { lower, origin };
}

// Where the term stands in the text, case ignored, as indexes of the text; hits do not overlap.
export function findTerm(text: string, term: string): Span[] {
  const needle = term.toLowerCase();
  if (needle === '') return [];
  const { lower, origin } = folded(text);
  const spans: Span[] = [];
  let from = lower.indexOf(needle);
  while (from !== -1) {
    const last = origin[from + needle.length - 1] ?? text.length - 1;
    const end = last + String.fromCodePoint(text.codePointAt(last) ?? 0).length;
    spans.push([origin[from] ?? 0, end]);
    from = lower.indexOf(needle, from + needle.length);
  }
  return spans;
}

export interface MarkedText {
  before: string;
  hit: string;
  after: string;
}

// The text cut around the first place the term stands, or null when it is not in it.
export function markFirst(text: string, term: string): MarkedText | null {
  const [first] = findTerm(text, term);
  if (first === undefined) return null;
  return {
    before: text.slice(0, first[0]),
    hit: text.slice(first[0], first[1]),
    after: text.slice(first[1]),
  };
}
