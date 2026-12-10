import { NAV_ITEMS } from '../../app/layout/navigation';
import { keyNumberMatch, matchWord, type Range } from '../../shared/lib/fuzzy';
import {
  BOARD_PARAM,
  NEW_BOARD_PARAM,
  FROM_TEXT_PARAM,
  NEW_PARAM,
  NOTES_PARAM,
  OVERVIEW_PARAM,
  TICKET_PARAM,
  type BoardVisit,
} from '../board/BoardPage';
import type { Board } from '../boards/queries';
import type { DispatcherCommand, DispatcherStatus } from '../dispatcher/statusQueries';
import { FIELD_LABELS } from '../search/messages';
import type { SearchHit } from '../search/queries';
import { hitName, openTarget } from '../search/target';
import { SECTIONS, sectionText, subPageText } from '../settings/sections';
import { canStartPlanning } from '../board/TicketPlanning';
import { COLUMN_LABELS, PRIORITIES, PRIORITY_LABELS, STATUSES } from '../tickets/labels';
import type { Priority, Ticket, TicketCard, TicketStatus } from '../tickets/queries';

export type PaletteGroup =
  | 'this'
  | 'recent'
  | 'actions'
  | 'pages'
  | 'boards'
  | 'tickets'
  | 'settings'
  // the two groups of the text search of the daemon, which come after the ranked ones
  | 'text'
  | 'everywhere';

// The groups the entries of the palette are ranked in.
export const GROUPS: readonly PaletteGroup[] = [
  'this',
  'recent',
  'actions',
  'pages',
  'boards',
  'tickets',
  'settings',
];

export const GROUP_TITLES: Readonly<Record<PaletteGroup, string>> = {
  this: 'This ticket',
  recent: 'Recent',
  actions: 'Actions',
  pages: 'Pages',
  boards: 'Boards',
  tickets: 'Tickets',
  settings: 'Settings',
  text: 'Found in text',
  everywhere: 'Search',
};

// Hits a group shows at most; the rest asks for a narrower search.
export const GROUP_LIMIT = 20;

export type TicketAction =
  | { type: 'move'; status: TicketStatus }
  | { type: 'priority'; priority: Priority }
  | { type: 'copy' }
  | { type: 'plan' };

export type PaletteTarget =
  | { kind: 'go'; to: string; state?: BoardVisit }
  | { kind: 'dispatcher'; command: DispatcherCommand }
  | { kind: 'ticket'; action: TicketAction };

// A prefix of the query limits it to some groups: `>` commands, `#` tickets.
export type PaletteScope = 'commands' | 'tickets';

export const SCOPE_GROUPS: Readonly<Record<PaletteScope, readonly PaletteGroup[]>> = {
  commands: ['this', 'actions'],
  tickets: ['tickets'],
};

export interface PaletteEntry {
  // unique across the palette
  id: string;
  group: PaletteGroup;
  label: string;
  // a ticket key shown beside its board context
  key?: string;
  detail?: string;
  // lowercase text the words of a query are looked for in
  text: string;
  // lowercase names a query equal to one of them puts first
  names?: readonly string[];
  // set on a ticket: the key shows its preview, the number finds it alone
  ticketKey?: string;
  number?: number;
  // a text found by the daemon, with its marks between U+0002 and U+0003
  snippet?: string;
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
  if (hasBoard) {
    entries.push(
      action('new-ticket', 'New ticket', 'create add', go(boardLink(NEW_PARAM))),
      action(
        'from-text',
        'Tickets from text',
        'create generate describe write',
        go(boardLink(FROM_TEXT_PARAM)),
      ),
    );
  }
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
    action('get-started', 'Get started', 'guide setup checklist first steps', go('/setup')),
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

// Pages without a sidebar entry.
export const OTHER_PAGES: readonly { id: string; path: string; label: string; words: string }[] = [
  { id: 'costs', path: '/costs', label: 'Costs', words: 'spending tokens dollars usage money' },
];

export function pageEntries(): PaletteEntry[] {
  return [
    ...NAV_ITEMS.map(({ id, path, label }) => ({ id, path, label, words: '' })),
    ...OTHER_PAGES,
  ].map(({ id, path, label, words }) => ({
    id: `page:${id}`,
    group: 'pages',
    label,
    text: `${label} page go to open ${words}`.trim().toLowerCase(),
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
function shortKey(ticket: TicketCard): string {
  return `${ticket.key.slice(0, ticket.key.lastIndexOf('-'))}-${String(ticket.number)}`;
}

export interface BoardTickets {
  board: Board;
  tickets: readonly TicketCard[];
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
        text: [ticket.key, short, ticket.title, board.name, ...ticket.labels]
          .join(' ')
          .toLowerCase(),
        names: [ticket.key.toLowerCase(), short.toLowerCase()],
        ticketKey: ticket.key,
        number: ticket.number,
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

// The open ticket's own commands; the panel's mutations run them.
export function thisTicketEntries(ticket: Ticket): PaletteEntry[] {
  const own = (id: string, label: string, words: string, action: TicketAction): PaletteEntry => ({
    id: `this:${id}`,
    group: 'this',
    label,
    detail: ticket.key,
    text: `${label} ${words} ${ticket.key}`.toLowerCase(),
    target: { kind: 'ticket', action },
  });
  const entries: PaletteEntry[] = [];
  for (const status of STATUSES) {
    // done asks for the acceptance first, in the panel
    if (status === ticket.status) continue;
    if (status === 'done' && ticket.acceptance.trim() === '') continue;
    entries.push(
      own(`move:${status}`, `Move to ${COLUMN_LABELS[status]}`, 'status column', {
        type: 'move',
        status,
      }),
    );
  }
  for (const priority of PRIORITIES) {
    if (priority === ticket.priority) continue;
    entries.push(
      own(`priority:${priority}`, `Set priority to ${PRIORITY_LABELS[priority]}`, 'prio', {
        type: 'priority',
        priority,
      }),
    );
  }
  entries.push(own('copy', 'Copy ticket ID', 'key clipboard', { type: 'copy' }));
  if (canStartPlanning(ticket)) {
    entries.push(own('plan', 'Start planning', 'plan', { type: 'plan' }));
  }
  return entries;
}

const KIND_NAMES: Readonly<Record<SearchHit['kind'], string>> = {
  ticket: 'Ticket',
  question: 'Question',
  note: 'Note',
  run: 'Run',
};

// The daemon's text hits in its order, without runs and without tickets the title search shows.
export function textEntries(
  hits: readonly SearchHit[],
  shownTickets: ReadonlySet<string>,
): PaletteEntry[] {
  return hits.flatMap((hit) => {
    if (hit.kind === 'run') return [];
    if (hit.kind === 'ticket' && hit.key && shownTickets.has(hit.key)) return [];
    const open = openTarget(hit);
    if (open?.kind !== 'go') return [];
    const name = hitName(hit);
    return [
      {
        id: `text:${hit.kind}:${hit.id}`,
        group: 'text',
        label: hit.title,
        ...(name === '' ? {} : { key: name }),
        detail: `${KIND_NAMES[hit.kind]} - ${FIELD_LABELS[hit.field]}`,
        text: '',
        snippet: hit.snippet,
        ...(hit.kind === 'ticket' && hit.key ? { ticketKey: hit.key } : {}),
        target: { kind: 'go', to: open.to, ...(open.state ? { state: open.state } : {}) },
      } satisfies PaletteEntry,
    ];
  });
}

// Leads to the search page with the words of the palette.
export function everywhereEntry(words: string): PaletteEntry {
  return {
    id: 'everywhere',
    group: 'everywhere',
    label: `Search everywhere for "${words}"`,
    text: '',
    target: go(`/search?${new URLSearchParams({ q: words }).toString()}`),
  };
}

export interface EntryMarks {
  label: readonly Range[];
  key: readonly Range[];
  detail: readonly Range[];
}

export interface PaletteHits {
  group: PaletteGroup;
  entries: PaletteEntry[];
  // the matched characters of each entry, in the order of `entries`
  marks: EntryMarks[];
  // more entries match than the group shows
  more: boolean;
}

const NO_MARKS: EntryMarks = { label: [], key: [], detail: [] };
const EXACT_NAME = 1000;
const TEXT_ONLY = 15;
// A ticket named by its key outranks one that only mentions it.
const KEY_WEIGHT = 1.3;

interface Scored {
  entry: PaletteEntry;
  marks: EntryMarks;
  score: number;
}

// Each word has to be found in the label, key, detail or the hidden text.
function scoreEntry(entry: PaletteEntry, words: readonly string[]): Scored | null {
  const label: Range[] = [];
  const key: Range[] = [];
  const detail: Range[] = [];
  let score = 0;
  for (const word of words) {
    const inLabel = matchWord(word, entry.label);
    const byNumber =
      entry.key !== undefined && entry.number !== undefined
        ? keyNumberMatch(word, entry.key)
        : null;
    const inKey = byNumber ?? (entry.key ? matchWord(word, entry.key) : null);
    const inDetail = entry.detail ? matchWord(word, entry.detail) : null;
    const inNames = (entry.names ?? []).map((name) => matchWord(word, name));
    const idScore = Math.max(
      inKey?.score ?? -Infinity,
      ...inNames.map((m) => m?.score ?? -Infinity),
    );
    const best = Math.max(
      inLabel?.score ?? -Infinity,
      idScore * KEY_WEIGHT,
      (inDetail?.score ?? -Infinity) * 0.5,
      entry.text.includes(word) ? TEXT_ONLY : -Infinity,
    );
    if (best === -Infinity) return null;
    score += best;
    label.push(...(inLabel?.ranges ?? []));
    key.push(...(inKey?.ranges ?? []));
    detail.push(...(inDetail?.ranges ?? []));
  }
  if (entry.names?.includes(words.join(' ')) === true) score += EXACT_NAME;
  return { entry, marks: { label, key, detail }, score };
}

// One pass over the entries; the best matches of a group come first, up to the group limit.
export function searchEntries(
  entries: readonly PaletteEntry[],
  words: readonly string[],
): PaletteHits[] {
  const found = new Map<PaletteGroup, Scored[]>();
  for (const entry of entries) {
    const scored =
      words.length === 0 ? { entry, marks: NO_MARKS, score: 0 } : scoreEntry(entry, words);
    if (!scored) continue;
    const list = found.get(entry.group) ?? [];
    list.push(scored);
    found.set(entry.group, list);
  }
  const ranked = GROUPS.flatMap((group) => {
    const all = found.get(group) ?? [];
    if (all.length === 0) return [];
    // a stable sort: equal scores keep the order the entries came in
    const shown = [...all].sort((a, b) => b.score - a.score).slice(0, GROUP_LIMIT);
    const hits: PaletteHits = {
      group,
      entries: shown.map((item) => item.entry),
      marks: shown.map((item) => item.marks),
      more: all.length > shown.length,
    };
    return [{ hits, best: shown[0]?.score ?? 0 }];
  });
  if (words.length > 0) {
    const top = Math.max(...ranked.map((item) => item.best));
    // with a query the best match leads; this ticket keeps the lead on a tie
    const rank = (item: (typeof ranked)[number]) =>
      item.hits.group === 'this' && item.best >= top ? Infinity : item.best;
    ranked.sort((a, b) => rank(b) - rank(a));
  }
  return ranked.map((item) => item.hits);
}
