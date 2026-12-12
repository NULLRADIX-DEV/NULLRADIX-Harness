import type { MemoryKind } from './queries';

// The longest description the daemon takes, in UTF-16 units like the length of a field.
export const DESCRIPTION_MAX = 300;

// What an empty Why and How to apply field hints at, per kind; a plain doc or journal has none.
export interface DetailHints {
  why: string;
  howToApply: string;
}

const NONE: DetailHints = { why: '', howToApply: '' };

export const DETAIL_HINTS: Readonly<Record<MemoryKind, DetailHints>> = {
  rule: {
    why: 'The reason behind the rule: an incident, a preference or a constraint.',
    howToApply: 'When it applies and what to do, with the edge cases.',
  },
  constraint: {
    why: 'What forces the limit: a platform, a contract or a cost.',
    howToApply: 'What to do and what never to do because of it.',
  },
  decision: {
    why: 'What led to the decision and what was given up.',
    howToApply: 'What follows from it for new work.',
  },
  experience: {
    why: 'What went wrong or right, and the cause.',
    howToApply: 'What to do next time in a like case.',
  },
  knowledge: {
    why: 'Why this matters or where it comes from.',
    howToApply: '',
  },
  doc: NONE,
  journal: NONE,
};

export type OriginKind = 'run' | 'session' | 'claude-session';

export interface Origin {
  kind: OriginKind;
  id: string;
}

const ORIGIN_KINDS: readonly OriginKind[] = ['run', 'session', 'claude-session'];

// `kind:id` as the daemon stores it; anything else is not an origin.
export function parseOrigin(ref: string | null | undefined): Origin | null {
  if (ref == null) return null;
  const at = ref.indexOf(':');
  if (at < 1) return null;
  const kind = ORIGIN_KINDS.find((known) => known === ref.slice(0, at));
  const id = ref.slice(at + 1);
  return kind === undefined || id === '' ? null : { kind, id };
}

export const ORIGIN_LABELS: Readonly<Record<OriginKind, string>> = {
  run: 'Run',
  session: 'Session',
  'claude-session': 'Claude session',
};
