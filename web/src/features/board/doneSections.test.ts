import { describe, expect, it } from 'vitest';
import {
  buildDoneLayout,
  cardEntries,
  doneEntries,
  isArchived,
  type DoneCard,
  type DoneOptions,
} from './doneSections';

const DAY = 24 * 60 * 60 * 1000;
// Local noon, so day boundaries do not depend on the zone the tests run in.
const NOW = new Date(2026, 11, 7, 12, 0, 0).getTime();
const MIDNIGHT = new Date(2026, 11, 7, 0, 0, 0).getTime();

function card(number: number, overrides: Partial<DoneCard> = {}): DoneCard {
  return {
    key: `ARC-${String(number).padStart(4, '0')}`,
    number,
    doneAt: NOW,
    spec: null,
    awaitingMerge: false,
    ...overrides,
  };
}

function options(overrides: Partial<DoneOptions> = {}): DoneOptions {
  return {
    grouping: 'time',
    archiveDays: 0,
    showArchived: false,
    filtering: false,
    now: NOW,
    ...overrides,
  };
}

function titles(cards: readonly DoneCard[], overrides: Partial<DoneOptions> = {}) {
  return buildDoneLayout(cards, options(overrides)).sections.map((section) => ({
    title: section.title,
    keys: section.cards.map((each) => each.number),
    folded: section.folded,
  }));
}

describe('time sections', () => {
  it('splits at midnight and at seven days, newest first', () => {
    const cards = [
      card(1, { doneAt: NOW - 8 * DAY }),
      card(2, { doneAt: MIDNIGHT - 1 }),
      card(3, { doneAt: MIDNIGHT }),
      card(4, { doneAt: NOW - 7 * DAY + 1 }),
      card(5, { doneAt: NOW - 7 * DAY }),
      card(6, { doneAt: NOW }),
    ];
    expect(titles(cards)).toEqual([
      { title: 'Today', keys: [6, 3], folded: false },
      { title: 'Last 7 days', keys: [2, 4], folded: false },
      { title: 'Older', keys: [5, 1], folded: true },
    ]);
  });

  it('counts a card newer than the clock as today, as the clock is up to a minute old', () => {
    const late = new Date(2026, 11, 7, 23, 59, 45).getTime();
    const afterMidnight = new Date(2026, 11, 8, 0, 0, 20).getTime();
    expect(titles([card(1, { doneAt: afterMidnight })], { now: late })).toEqual([
      { title: 'Today', keys: [1], folded: false },
    ]);
  });

  it('leaves out empty sections and puts a card without a time into Older', () => {
    const cards = [card(1, { doneAt: null }), card(2, { doneAt: NOW - 30 * DAY })];
    expect(titles(cards)).toEqual([{ title: 'Older', keys: [2, 1], folded: false }]);
  });

  it('breaks equal times by the higher number first', () => {
    expect(titles([card(1), card(3), card(2)])).toEqual([
      { title: 'Today', keys: [3, 2, 1], folded: false },
    ]);
  });

  it('keeps Older folded when it follows another section', () => {
    const cards = [card(1), card(2, { doneAt: NOW - 20 * DAY })];
    expect(titles(cards).map((section) => section.folded)).toEqual([false, true]);
  });
});

describe('awaiting merge', () => {
  it('comes first, out of the time sections, even when old', () => {
    const cards = [
      card(1),
      card(2, { awaitingMerge: true, doneAt: NOW - 40 * DAY }),
      card(3, { awaitingMerge: true, doneAt: NOW - 50 * DAY }),
    ];
    expect(titles(cards)).toEqual([
      { title: 'Awaiting merge', keys: [2, 3], folded: false },
      { title: 'Today', keys: [1], folded: false },
    ]);
  });

  it('opens the first section only: a folded Older after it stays folded', () => {
    const cards = [card(1, { awaitingMerge: true }), card(2, { doneAt: NOW - 20 * DAY })];
    expect(titles(cards).map((section) => section.folded)).toEqual([false, true]);
  });
});

describe('spec sections', () => {
  it('orders specs by their newest card with No spec last', () => {
    const cards = [
      card(1, { spec: '001-login', doneAt: NOW - 3 * DAY }),
      card(2, { spec: null, doneAt: NOW }),
      card(3, { spec: '002-board', doneAt: NOW - 1 * DAY }),
      card(4, { spec: '001-login', doneAt: NOW - 2 * DAY }),
      card(5, { spec: '  ', doneAt: NOW - 1 * DAY }),
    ];
    expect(titles(cards, { grouping: 'spec' })).toEqual([
      { title: '002-board', keys: [3], folded: false },
      { title: '001-login', keys: [4, 1], folded: false },
      { title: 'No spec', keys: [2, 5], folded: false },
    ]);
  });

  it('folds a section whose newest card is seven days old, but never the first', () => {
    const cards = [
      card(1, { spec: 'a', doneAt: NOW - 7 * DAY }),
      card(2, { spec: 'b', doneAt: NOW - 7 * DAY + 1 }),
      card(3, { spec: 'c', doneAt: NOW - 9 * DAY }),
    ];
    expect(titles(cards, { grouping: 'spec' })).toEqual([
      { title: 'b', keys: [2], folded: false },
      { title: 'a', keys: [1], folded: true },
      { title: 'c', keys: [3], folded: true },
    ]);
    expect(
      titles([card(4, { spec: 'old', doneAt: NOW - 30 * DAY })], { grouping: 'spec' })[0]?.folded,
    ).toBe(false);
  });

  it('puts awaiting merge in front of the specs', () => {
    const cards = [card(1, { spec: 'a' }), card(2, { spec: 'a', awaitingMerge: true })];
    expect(titles(cards, { grouping: 'spec' }).map((section) => section.title)).toEqual([
      'Awaiting merge',
      'a',
    ]);
  });
});

describe('archive', () => {
  it('archives past the cutoff only, and counts what it holds back', () => {
    const cards = [
      card(1, { doneAt: NOW - 14 * DAY }),
      card(2, { doneAt: NOW - 14 * DAY - 1 }),
      card(3, { doneAt: NOW - 30 * DAY }),
      card(4),
    ];
    const layout = buildDoneLayout(cards, options({ archiveDays: 14 }));
    expect(layout.sections.flatMap((section) => section.cards.map((each) => each.number))).toEqual([
      4, 1,
    ]);
    expect(layout).toMatchObject({ shown: 2, archived: 2, archivable: 2 });
  });

  it('never archives a card awaiting merge or one without a time, and never with 0 days', () => {
    expect(isArchived(card(1, { awaitingMerge: true, doneAt: 0 }), 7, NOW)).toBe(false);
    expect(isArchived(card(2, { doneAt: null }), 7, NOW)).toBe(false);
    expect(isArchived(card(3, { doneAt: 0 }), 0, NOW)).toBe(false);
    expect(isArchived(card(4, { doneAt: 0 }), 7, NOW)).toBe(true);
  });

  it('shows archived cards when asked, still counting them as archivable', () => {
    const cards = [card(1, { doneAt: NOW - 30 * DAY }), card(2)];
    const layout = buildDoneLayout(cards, options({ archiveDays: 7, showArchived: true }));
    expect(layout).toMatchObject({ shown: 2, archived: 0, archivable: 1 });
  });

  it('shows archived cards while a filter is on', () => {
    const cards = [card(1, { doneAt: NOW - 30 * DAY }), card(2)];
    const layout = buildDoneLayout(cards, options({ archiveDays: 7, filtering: true }));
    expect(layout).toMatchObject({ shown: 2, archived: 0 });
  });
});

describe('entries', () => {
  const cards = [
    card(1),
    card(2, { doneAt: NOW - 3 * DAY }),
    card(3, { doneAt: NOW - 30 * DAY }),
    card(4, { doneAt: NOW - 31 * DAY }),
  ];
  const layout = buildDoneLayout(cards, options());

  function shape(entries: ReturnType<typeof doneEntries>) {
    return entries.map((entry) =>
      entry.kind === 'head'
        ? `${entry.title}${entry.folded ? ' (folded)' : ''} ${String(entry.count)}`
        : String(entry.card.number),
    );
  }

  it('lists the cards of open sections and only the head of a folded one', () => {
    expect(shape(doneEntries(layout, {}, false))).toEqual([
      'Today 1',
      '1',
      'Last 7 days 1',
      '2',
      'Older (folded) 2',
    ]);
  });

  it('follows what the person toggled', () => {
    const toggled = { older: false, today: true };
    expect(shape(doneEntries(layout, toggled, false))).toEqual([
      'Today (folded) 1',
      'Last 7 days 1',
      '2',
      'Older 2',
      '3',
      '4',
    ]);
  });

  it('opens every section while filtering, whatever was toggled', () => {
    const entries = doneEntries(layout, { today: true }, true);
    expect(entries.some((entry) => entry.kind === 'head' && entry.folded)).toBe(false);
    expect(entries.filter((entry) => entry.kind === 'card')).toHaveLength(4);
  });

  it('keys heads apart from cards', () => {
    const keys = doneEntries(layout, {}, true).map((entry) => entry.key);
    expect(new Set(keys).size).toBe(keys.length);
    expect(cardEntries(cards).map((entry) => entry.key)).toEqual(cards.map((each) => each.key));
  });
});
