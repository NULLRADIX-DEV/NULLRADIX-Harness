import { NAV_ITEMS } from '../../app/layout/navigation';
import { hasEveryWord } from '../../shared/lib/words';
import {
  BOARD_PARAM,
  NEW_BOARD_PARAM,
  NEW_PARAM,
  NOTES_PARAM,
  OVERVIEW_PARAM,
  TICKET_PARAM,
} from '../board/BoardPage';
import type { Board } from '../boards/queries';
import type { DispatcherStatus } from '../dispatcher/statusQueries';
import { SECTIONS, sectionText, subPageText } from '../settings/sections';
import { COLUMN_LABELS } from '../tickets/labels';
import type { Ticket } from '../tickets/queries';

export type PaletteGroup = 'actions' | 'pages' | 'boards' | 'tickets' | 'settings';

export const GROUPS: readonly PaletteGroup[] = [
  'actions',
  'pages',
  'boards',
  'tickets',
  'settings',
];

export const GROUP_TITLES: Readonly<Record<PaletteGroup, string>> = {
  actions: 'Actions',
  pages: 'Pages',
  boards: 'Boards',
  tickets: 'Tickets',
  settings: 'Settings',
};

// Hits a group shows at most; the rest asks for a narrower search.
export const GROUP_LIMIT = 20;

export type DispatcherCommand = 'pause' | 'resume' | 'enable' | 'disable' | 'pass';

export type PaletteTarget =
  { kind: 'go'; to: string } | { kind: 'dispatcher'; command: DispatcherCommand };

export interface PaletteEntry {
  // unique across the palette
  id: string;
  group: PaletteGroup;
  label: string;
  // a ticket key shown before the label
  key?: string;
  detail?: string;
  // lowercase text the words of a query are looked for in
  text: string;
  // lowercase names a query equal to one of them puts first
  names?: readonly string[];
  target: PaletteTarget;
}

function go(to: string): PaletteTarget {
  return { kind: 'go', to };
}

function boardLink(param: string): string {
  return `/board?${param}=1`;
}

function action(id: string, label: string, words: string, target: PaletteTarget): PaletteEntry {
  return {
    id: `action:${id}`,
    group: 'actions',
    label,
    text: `${label} ${words}`.toLowerCase(),
    target,
  };
}

function dispatcherAction(id: DispatcherCommand, label: string): PaletteEntry {
  return action(id, label, 'dispatcher', { kind: 'dispatcher', command: id });
}

// The actions offered now; a board action needs a board as its button does.
export function actionEntries(
  hasBoard: boolean,
  status: DispatcherStatus | undefined,
): PaletteEntry[] {
  const entries: PaletteEntry[] = [];
  if (hasBoard)
    entries.push(action('new-ticket', 'New ticket', 'create add', go(boardLink(NEW_PARAM))));
  entries.push(
    action('new-board', 'New board', 'create add project', go(boardLink(NEW_BOARD_PARAM))),
  );
  if (hasBoard)
    entries.push(action('notes', 'Open notes', 'board ideas', go(boardLink(NOTES_PARAM))));
  entries.push(
    action(
      'overview',
      'Open the dispatcher overview',
      'workers log suggestions',
      go(boardLink(OVERVIEW_PARAM)),
    ),
  );
  if (status) {
    entries.push(
      status.state === 'paused'
        ? dispatcherAction('resume', 'Resume the dispatcher')
        : dispatcherAction('pause', 'Pause the dispatcher for 1 h'),
      status.enabled
        ? dispatcherAction('disable', 'Disable the dispatcher')
        : dispatcherAction('enable', 'Enable the dispatcher'),
      dispatcherAction('pass', 'Run a dispatcher pass now'),
    );
  }
  return entries;
}

export function pageEntries(): PaletteEntry[] {
  return NAV_ITEMS.map(({ id, path, label }) => ({
    id: `page:${id}`,
    group: 'pages',
    label,
    text: `${label} page go to open`.toLowerCase(),
    target: go(path),
  }));
}

export function boardEntries(boards: readonly Board[]): PaletteEntry[] {
  return boards.map((board) => ({
    id: `board:${board.id}`,
    group: 'boards',
    label: board.name,
    detail: board.projectKey,
    text: [board.name, board.projectKey, board.repositoryName ?? ''].join(' ').toLowerCase(),
    target: go(`/board?${BOARD_PARAM}=${encodeURIComponent(board.id)}`),
  }));
}

// `ARC-0007` is also found as `ARC-7`, the way the CLI accepts it.
function shortKey(ticket: Ticket): string {
  return `${ticket.key.slice(0, ticket.key.lastIndexOf('-'))}-${String(ticket.number)}`;
}

export interface BoardTickets {
  board: Board;
  tickets: readonly Ticket[];
}

export function ticketEntries(lists: readonly BoardTickets[]): PaletteEntry[] {
  return lists.flatMap(({ board, tickets }) =>
    tickets.map((ticket) => {
      const short = shortKey(ticket);
      return {
        id: `ticket:${ticket.key}`,
        group: 'tickets',
        key: ticket.key,
        label: ticket.title,
        detail: [board.name, COLUMN_LABELS[ticket.column], ...ticket.labels].join(' - '),
        text: [ticket.key, short, ticket.title, ...ticket.labels].join(' ').toLowerCase(),
        names: [ticket.key.toLowerCase(), short.toLowerCase()],
        target: go(`/board?${TICKET_PARAM}=${encodeURIComponent(ticket.key)}`),
      } satisfies PaletteEntry;
    }),
  );
}

export function settingsEntries(): PaletteEntry[] {
  return SECTIONS.flatMap((section) => [
    {
      id: `settings:${section.id}`,
      group: 'settings',
      label: section.title,
      detail: section.hint,
      text: sectionText(section),
      target: go(`/settings#${section.id}`),
    } satisfies PaletteEntry,
    ...(section.subs ?? []).map(
      (sub) =>
        ({
          id: `settings:${section.id}/${sub.id}`,
          group: 'settings',
          label: `${section.title}: ${sub.label}`,
          detail: sub.hint,
          text: `${section.title.toLowerCase()} ${subPageText(sub)}`,
          target: go(`/settings#${section.id}/${sub.id}`),
        }) satisfies PaletteEntry,
    ),
  ]);
}

export interface PaletteHits {
  group: PaletteGroup;
  entries: PaletteEntry[];
  // more entries match than the group shows
  more: boolean;
}

// One pass over the entries; an exact name comes first, each group keeps its first hits.
export function searchEntries(
  entries: readonly PaletteEntry[],
  words: readonly string[],
): PaletteHits[] {
  const whole = words.join(' ');
  const exact = new Map<PaletteGroup, PaletteEntry[]>();
  const rest = new Map<PaletteGroup, PaletteEntry[]>();
  const counts = new Map<PaletteGroup, number>();
  for (const entry of entries) {
    if (!hasEveryWord(entry.text, words)) continue;
    counts.set(entry.group, (counts.get(entry.group) ?? 0) + 1);
    const bucket = entry.names?.includes(whole) === true ? exact : rest;
    const list = bucket.get(entry.group) ?? [];
    if (list.length < GROUP_LIMIT) list.push(entry);
    bucket.set(entry.group, list);
  }
  return GROUPS.flatMap((group) => {
    const shown = [...(exact.get(group) ?? []), ...(rest.get(group) ?? [])].slice(0, GROUP_LIMIT);
    if (shown.length === 0) return [];
    return [{ group, entries: shown, more: (counts.get(group) ?? 0) > shown.length }];
  });
}
