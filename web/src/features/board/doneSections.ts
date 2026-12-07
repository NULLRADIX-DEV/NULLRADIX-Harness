import type { InterfaceSettings } from '../../shared/lib/interfaceSettings';
import type { TicketCard } from '../tickets/queries';

const DAY_MS = 24 * 60 * 60 * 1000;
const RECENT_MS = 7 * DAY_MS;

export type DoneGrouping = InterfaceSettings['doneGrouping'];

export type DoneCard = Pick<TicketCard, 'key' | 'number' | 'doneAt' | 'spec' | 'awaitingMerge'>;

export interface DoneSection<T extends DoneCard = TicketCard> {
  key: string;
  title: string;
  cards: T[];
  // folded until the person opens it, before any toggle
  folded: boolean;
}

export interface DoneLayout<T extends DoneCard = TicketCard> {
  sections: DoneSection<T>[];
  // the cards in the sections
  shown: number;
  // the cards the archive rule keeps out of the sections right now
  archived: number;
  // the cards the archive rule applies to, shown or not
  archivable: number;
}

export interface DoneOptions {
  grouping: DoneGrouping;
  archiveDays: number;
  showArchived: boolean;
  // a board filter is on: archived cards show and no section is folded
  filtering: boolean;
  now: number;
}

// One line of a column list: a card, or the head of a done section.
export type ListEntry<T extends { key: string } = TicketCard> =
  | { kind: 'card'; key: string; card: T }
  | { kind: 'head'; key: string; section: string; title: string; count: number; folded: boolean };

export const AWAITING_MERGE_KEY = 'awaiting-merge';

// Newest first; cards without a time last, equal times by the higher number.
function byNewest(a: DoneCard, b: DoneCard): number {
  const first = a.doneAt ?? null;
  const second = b.doneAt ?? null;
  if (first === null || second === null) {
    if (first === second) return b.number - a.number;
    return first === null ? 1 : -1;
  }
  return first === second ? b.number - a.number : second - first;
}

// Only a card that is not awaiting its merge and has a time can be archived.
export function isArchived(card: DoneCard, archiveDays: number, now: number): boolean {
  const at = card.doneAt ?? null;
  if (archiveDays <= 0 || card.awaitingMerge || at === null) return false;
  return now - at > archiveDays * DAY_MS;
}

function startOfDay(now: number, daysAfter: number): number {
  const day = new Date(now);
  return new Date(day.getFullYear(), day.getMonth(), day.getDate() + daysAfter).getTime();
}

const TIME_SECTIONS = [
  { key: 'today', title: 'Today' },
  { key: 'week', title: 'Last 7 days' },
  { key: 'older', title: 'Older' },
] as const;

// Cards come newest first, so each bucket keeps that order; Older starts folded.
function timeSections<T extends DoneCard>(cards: readonly T[], now: number): DoneSection<T>[] {
  const today = startOfDay(now, 0);
  const tomorrow = startOfDay(now, 1);
  const buckets: Record<(typeof TIME_SECTIONS)[number]['key'], T[]> = {
    today: [],
    week: [],
    older: [],
  };
  for (const card of cards) {
    const at = card.doneAt ?? null;
    if (at === null) buckets.older.push(card);
    else if (at >= today && at < tomorrow) buckets.today.push(card);
    else if (now - at < RECENT_MS) buckets.week.push(card);
    else buckets.older.push(card);
  }
  return TIME_SECTIONS.map(({ key, title }) => ({
    key,
    title,
    cards: buckets[key],
    folded: key === 'older',
  })).filter((section) => section.cards.length > 0);
}

// One section per spec by its newest card, "No spec" last; a week-old newest card folds it.
function specSections<T extends DoneCard>(cards: readonly T[], now: number): DoneSection<T>[] {
  const groups = new Map<string, T[]>();
  for (const card of cards) {
    const spec = card.spec?.trim() ?? '';
    const group = groups.get(spec);
    if (group === undefined) groups.set(spec, [card]);
    else group.push(card);
  }
  const named = [...groups].filter(([spec]) => spec !== '');
  const none = [...groups].filter(([spec]) => spec === '');
  return [...named, ...none].map(([spec, group]) => {
    const newest = group[0]?.doneAt ?? null;
    return {
      key: `spec:${spec}`,
      title: spec === '' ? 'No spec' : spec,
      cards: group,
      folded: newest === null || now - newest >= RECENT_MS,
    };
  });
}

// The done column as sections: awaiting merge first, then by time or spec; the first stays open.
export function buildDoneLayout<T extends DoneCard>(
  cards: readonly T[],
  options: DoneOptions,
): DoneLayout<T> {
  const reveal = options.showArchived || options.filtering;
  const archivable = cards.filter((card) =>
    isArchived(card, options.archiveDays, options.now),
  ).length;
  const visible = (
    reveal
      ? [...cards]
      : cards.filter((card) => !isArchived(card, options.archiveDays, options.now))
  ).sort(byNewest);
  const awaiting = visible.filter((card) => card.awaitingMerge);
  const rest = visible.filter((card) => !card.awaitingMerge);
  const grouped =
    options.grouping === 'spec' ? specSections(rest, options.now) : timeSections(rest, options.now);
  const all: DoneSection<T>[] =
    awaiting.length > 0
      ? [
          { key: AWAITING_MERGE_KEY, title: 'Awaiting merge', cards: awaiting, folded: false },
          ...grouped,
        ]
      : grouped;
  return {
    sections: all.map((section, at) => ({ ...section, folded: at > 0 && section.folded })),
    shown: visible.length,
    archived: cards.length - visible.length,
    archivable,
  };
}

export function cardEntries<T extends { key: string }>(cards: readonly T[]): ListEntry<T>[] {
  return cards.map((card) => ({ kind: 'card', key: card.key, card }));
}

// Heads and the cards of the sections that are open; a filter opens every section.
export function doneEntries<T extends DoneCard>(
  layout: DoneLayout<T>,
  toggled: Readonly<Record<string, boolean>>,
  filtering: boolean,
): ListEntry<T>[] {
  return layout.sections.flatMap((section) => {
    const folded = !filtering && (toggled[section.key] ?? section.folded);
    const head: ListEntry<T> = {
      kind: 'head',
      key: `head:${section.key}`,
      section: section.key,
      title: section.title,
      count: section.cards.length,
      folded,
    };
    return folded ? [head] : [head, ...cardEntries(section.cards)];
  });
}
