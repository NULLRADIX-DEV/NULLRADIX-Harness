import { describe, expect, it } from 'vitest';
import { queryWords } from '../../shared/lib/words';
import { board, cardOf, ticket } from '../../test/boardServer';
import type { Ticket } from '../tickets/queries';
import { statusDto } from '../../test/dispatcherFixture';
import {
  GROUP_LIMIT,
  actionEntries,
  boardEntries,
  pageEntries,
  searchEntries,
  settingsEntries,
  ticketEntries,
  type PaletteEntry,
} from './entries';

function search(entries: readonly PaletteEntry[], query: string) {
  return searchEntries(entries, queryWords(query));
}

function labels(entries: readonly PaletteEntry[], query: string): string[] {
  return search(entries, query).flatMap((group) => group.entries.map((entry) => entry.label));
}

const main = board();

// The palette searches the cards of each board.
function card(overrides: Partial<Ticket> = {}) {
  return cardOf(ticket(overrides));
}

describe('ticketEntries', () => {
  const tickets = ticketEntries([
    {
      board: main,
      tickets: [
        card({ number: 7, title: 'Style the login', labels: ['ui'] }),
        card({ number: 70, title: 'Build the price list', labels: ['backend'] }),
        card({ number: 8, title: 'Mentions ARC-7 in passing', column: 'done' }),
      ],
    },
  ]);

  it('finds a ticket by its key, its title and its labels', () => {
    expect(labels(tickets, 'ARC-0070')).toEqual(['Build the price list']);
    expect(labels(tickets, 'login style')).toEqual(['Style the login']);
    expect(labels(tickets, 'backend')).toEqual(['Build the price list']);
  });

  it('puts the ticket named by the whole query first, also by its short key', () => {
    expect(labels(tickets, 'arc-7')).toEqual([
      'Style the login',
      'Build the price list',
      'Mentions ARC-7 in passing',
    ]);
    expect(labels(tickets, 'ARC-0008')[0]).toBe('Mentions ARC-7 in passing');
  });

  it('opens the ticket and names its board, column and labels', () => {
    const [entry] = search(tickets, 'login')[0]?.entries ?? [];
    expect(entry?.target).toEqual({ kind: 'go', to: '/board?ticket=ARC-0007' });
    expect(entry?.key).toBe('ARC-0007');
    expect(entry?.detail).toBe('Main - Backlog - ui');
  });

  it('does not look into the description', () => {
    const quiet = ticketEntries([{ board: main, tickets: [card({ description: 'secret word' })] }]);
    expect(search(quiet, 'secret')).toEqual([]);
  });
});

describe('searchEntries', () => {
  it('shows at most a limit per group and says more match', () => {
    const many = ticketEntries([
      {
        board: main,
        tickets: Array.from({ length: GROUP_LIMIT + 5 }, (_, at) =>
          card({ number: at + 1, title: `Task ${String(at + 1)}` }),
        ),
      },
    ]);
    const [group] = search(many, 'task');
    expect(group?.entries).toHaveLength(GROUP_LIMIT);
    expect(group?.more).toBe(true);
    expect(search(many, 'task 25')[0]?.more).toBe(false);
  });

  it('keeps an exact name found after the limit', () => {
    const many = ticketEntries([
      {
        board: main,
        tickets: Array.from({ length: GROUP_LIMIT + 5 }, (_, at) =>
          card({ number: at + 1, title: 'Same' }),
        ),
      },
    ]);
    const [group] = search(many, `ARC-${String(GROUP_LIMIT + 5)}`);
    expect(group?.entries.map((entry) => entry.key)).toEqual([`ARC-00${String(GROUP_LIMIT + 5)}`]);
    const all = search(many, 'same')[0];
    expect(all?.entries).toHaveLength(GROUP_LIMIT);
  });

  it('orders the groups as actions, pages, boards, tickets and settings', () => {
    const entries = [
      ...settingsEntries(),
      ...ticketEntries([{ board: main, tickets: [card({ title: 'Board polish' })] }]),
      ...boardEntries([board({ name: 'Board two' })]),
      ...pageEntries(),
      ...actionEntries(true, undefined),
    ];
    expect(search(entries, 'board').map((group) => group.group)).toEqual([
      'actions',
      'pages',
      'boards',
      'tickets',
      'settings',
    ]);
  });

  it('shows everything of a group without words', () => {
    expect(search(pageEntries(), '')[0]?.entries.map((entry) => entry.label)).toEqual([
      'Board',
      'Inbox',
      'Dashboard',
      'Questions',
      'Sessions',
      'Settings',
    ]);
  });
});

describe('actionEntries', () => {
  function actions(hasBoard: boolean, status?: Parameters<typeof statusDto>[0]) {
    return actionEntries(hasBoard, status && statusDto(status)).map((entry) => entry.label);
  }

  it('offers the board actions only with a board, as their buttons do', () => {
    expect(actions(true)).toEqual([
      'New ticket',
      'New board',
      'Open notes',
      'Open the dispatcher overview',
    ]);
    expect(actions(false)).toEqual(['New board', 'Open the dispatcher overview']);
  });

  it('offers pause or resume and enable or disable by the state of the dispatcher', () => {
    expect(actions(false, {}).slice(2)).toEqual([
      'Pause the dispatcher for 1 h',
      'Disable the dispatcher',
      'Run a dispatcher pass now',
    ]);
    expect(actions(false, { state: 'paused', enabled: false }).slice(2)).toEqual([
      'Resume the dispatcher',
      'Enable the dispatcher',
      'Run a dispatcher pass now',
    ]);
  });

  it('opens the dialogs through links of the board page', () => {
    const targets = actionEntries(true, undefined).map((entry) => entry.target);
    expect(targets).toEqual([
      { kind: 'go', to: '/board?new=1' },
      { kind: 'go', to: '/board?newBoard=1' },
      { kind: 'go', to: '/board?notes=1' },
      { kind: 'go', to: '/board?overview=1' },
    ]);
  });
});

describe('settingsEntries', () => {
  it('finds a section by the words of its settings', () => {
    const [entry] = search(settingsEntries(), 'never tickets with label')[0]?.entries ?? [];
    expect(entry?.target).toEqual({ kind: 'go', to: '/settings#dispatcher' });
  });

  it('finds a sub-page with the section title and opens it', () => {
    const found = search(settingsEntries(), 'dispatcher prompts')[0]?.entries ?? [];
    expect(found.map((entry) => entry.label)).toContain('Dispatcher: Prompts');
    expect(found.find((entry) => entry.label === 'Dispatcher: Prompts')?.target).toEqual({
      kind: 'go',
      to: '/settings#dispatcher/prompts',
    });
  });
});

describe('boardEntries', () => {
  it('finds a board by its project key and shows it', () => {
    const entries = boardEntries([main, board({ id: 'other', projectKey: 'OPS', name: 'Ops' })]);
    const [entry] = search(entries, 'ops')[0]?.entries ?? [];
    expect(entry?.target).toEqual({ kind: 'go', to: '/board?board=other' });
  });
});
