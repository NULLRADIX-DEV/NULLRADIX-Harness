import { useQueries, useQuery, type UseQueryResult } from '@tanstack/react-query';
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import { useNavigate } from 'react-router';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import type { Range } from '../../shared/lib/fuzzy';
import { Snippet, snippetParts } from '../../shared/lib/snippet';
import { queryWords } from '../../shared/lib/words';
import { Badge } from '../../shared/ui/Badge';
import { FormError } from '../../shared/ui/FormError';
import { SearchIcon } from '../../shared/ui/icons';
import { Dialog } from '../../shared/ui/Dialog';
import { boardsQuery, type Board } from '../boards/queries';
import { dispatcherStatusQuery, useDispatcherCommands } from '../dispatcher/statusQueries';
import { NO_SCOPE, searchQuery } from '../search/queries';
import { COLUMN_LABELS, PRIORITY_LABELS } from '../tickets/labels';
import { cardsQuery, ticketQuery, type TicketCard } from '../tickets/queries';
import {
  GROUP_TITLES,
  actionEntries,
  boardEntries,
  everywhereEntry,
  pageEntries,
  searchEntries,
  settingsEntries,
  SCOPE_GROUPS,
  textEntries,
  thisTicketEntries,
  ticketEntries,
  type EntryMarks,
  type PaletteEntry,
  type PaletteHits,
  type PaletteScope,
} from './entries';
import { loadRecents, recentEntries } from './recents';
import { useThisTicket } from './ThisTicket';
import './palette.css';

// Longer text finds nothing the shorter one would not.
export const QUERY_MAX = 200;

const STATIC_ENTRIES = [...pageEntries(), ...settingsEntries()];

interface TicketSearch {
  entries: PaletteEntry[];
  loading: boolean;
  failed: boolean;
}

// Tickets come from the cards of each board; they load only once the query has a word.
function useTicketSearch(boards: readonly Board[], enabled: boolean): TicketSearch {
  const combine = useCallback(
    (results: UseQueryResult<TicketCard[]>[]): TicketSearch => ({
      entries: ticketEntries(
        boards.flatMap((board, at) => {
          const tickets = results[at]?.data;
          return tickets ? [{ board, tickets }] : [];
        }),
      ),
      loading: results.some((result) => result.isLoading),
      failed: results.some((result) => result.isError),
    }),
    [boards],
  );
  return useQueries({
    queries: boards.map((board) => ({ ...cardsQuery(board.id), enabled })),
    combine,
  });
}

const NO_BOARDS: readonly Board[] = [];

// The text of tickets, questions and notes is asked of the daemon from two characters on.
export const TEXT_MIN_CHARS = 2;
export const TEXT_DELAY_MS = 250;
const TEXT_LIMIT = 5;
const TEXT_KINDS = ['ticket', 'question', 'note'] as const;

// A refusal of the words (too many, control characters) is the search page's to explain.
function isFailure(error: unknown): boolean {
  return error !== null && !(error instanceof ApiProblemError && error.status < 500);
}

function markRanges(text: string, ranges: readonly Range[]) {
  const parts: ReactNode[] = [];
  let at = 0;
  for (const [start, end] of ranges) {
    if (start > at) parts.push(text.slice(at, start));
    parts.push(<mark key={start}>{text.slice(start, end)}</mark>);
    at = end;
  }
  if (ranges.length === 0) return text;
  if (at < text.length) parts.push(text.slice(at));
  return parts;
}

const SCOPE_PREFIX: Readonly<Record<string, PaletteScope>> = { '>': 'commands', '#': 'tickets' };
const SCOPE_TITLES: Readonly<Record<PaletteScope, string>> = {
  commands: 'Commands',
  tickets: 'Tickets',
};

// Room for a preview beside the list.
const WIDE_QUERY = '(min-width: 900px)';
const PREVIEW_DELAY_MS = 150;

function useWide(): boolean {
  return useSyncExternalStore(
    (onChange) => {
      if (typeof window.matchMedia !== 'function') return () => undefined;
      const list = window.matchMedia(WIDE_QUERY);
      list.addEventListener('change', onChange);
      return () => {
        list.removeEventListener('change', onChange);
      };
    },
    () => typeof window.matchMedia === 'function' && window.matchMedia(WIDE_QUERY).matches,
    () => false,
  );
}

// The value once it has stayed the same for a moment, so a held arrow key asks for nothing.
function useSettled<T>(value: T, delay: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => {
      setSettled(value);
    }, delay);
    return () => {
      clearTimeout(timer);
    };
  }, [value, delay]);
  return settled;
}

function TicketPreview({ ticketKey }: { ticketKey: string }) {
  const { data, isError } = useQuery(ticketQuery(ticketKey));
  const ticket = data?.ticket;
  const lines = ticket?.description
    .split('\n')
    .filter((line) => line.trim() !== '')
    .slice(0, 6)
    .join('\n');
  return (
    <aside className="palette-preview" aria-label="Ticket preview">
      {ticket ? (
        <>
          <span className="palette-preview-key mono">{ticket.key}</span>
          <h3 className="palette-preview-title">{ticket.title}</h3>
          <div className="palette-preview-badges">
            <Badge tone="accent">{COLUMN_LABELS[ticket.column]}</Badge>
            <Badge tone={ticket.priority === 'urgent' ? 'danger' : 'neutral'}>
              {PRIORITY_LABELS[ticket.priority]}
            </Badge>
          </div>
          <p className="palette-preview-text muted">
            {lines === undefined || lines === '' ? 'No description.' : lines}
          </p>
        </>
      ) : (
        <p className="muted">{isError ? 'Could not load the preview.' : 'Loading...'}</p>
      )}
    </aside>
  );
}

// Search over boards, tickets, settings and actions; arrows choose, Enter runs, Escape closes.
export function CommandPalette({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate();
  const id = useId();
  const [query, setQuery] = useState('');
  const [scope, setScope] = useState<PaletteScope | null>(null);
  const [recents] = useState(loadRecents);
  const thisTicket = useThisTicket();
  const wide = useWide();
  // the highlighted entry, null until the first row of a query is shown
  const [chosen, setChosen] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const boards = useQuery(boardsQuery());
  const status = useQuery(dispatcherStatusQuery());
  const commands = useDispatcherCommands();
  const words = useMemo(() => queryWords(query), [query]);
  const boardList = boards.data ?? NO_BOARDS;
  const searching = words.length > 0 || scope === 'tickets';
  const tickets = useTicketSearch(boardList, searching);
  const own = thisTicket?.ticket;

  const entries = useMemo(
    () => [
      ...(own ? thisTicketEntries(own) : []),
      ...(words.length === 0 && scope === null ? recentEntries(recents) : []),
      ...actionEntries(boardList.length > 0, status.data),
      ...STATIC_ENTRIES,
      ...boardEntries(boardList),
      ...(searching ? tickets.entries : []),
    ],
    [own, recents, words.length, scope, boardList, status.data, searching, tickets.entries],
  );
  const ranked = useMemo(() => {
    const allowed = scope === null ? null : SCOPE_GROUPS[scope];
    const scoped = allowed ? entries.filter((entry) => allowed.includes(entry.group)) : entries;
    return searchEntries(scoped, words);
  }, [entries, scope, words]);

  // the daemon's text search: only for the words as typed, so an answer to older words never shows
  const typed = query.trim();
  const wanted = scope === null && typed.length >= TEXT_MIN_CHARS ? typed : '';
  const settledText = useSettled(wanted, TEXT_DELAY_MS);
  const asked = wanted !== '' && settledText === wanted ? wanted : '';
  const text = useQuery({
    ...searchQuery({ ...NO_SCOPE, q: asked, kinds: TEXT_KINDS, limit: TEXT_LIMIT }),
    enabled: asked !== '',
  });
  const found = asked === '' ? undefined : text.data?.items;
  const textFailed = asked !== '' && isFailure(text.error);
  const groups = useMemo(() => {
    const shown = new Set(
      ranked
        .find((group) => group.group === 'tickets')
        ?.entries.flatMap((entry) => (entry.ticketKey === undefined ? [] : [entry.ticketKey])),
    );
    const extra: PaletteHits[] = [];
    const hitEntries = textEntries(found ?? [], shown);
    if (hitEntries.length > 0) {
      extra.push({ group: 'text', entries: hitEntries, marks: [], more: false });
    }
    if (asked !== '') {
      extra.push({
        group: 'everywhere',
        entries: [everywhereEntry(asked)],
        marks: [],
        more: false,
      });
    }
    return [...ranked, ...extra];
  }, [ranked, found, asked]);
  const hits = groups.flatMap((group) => group.entries);
  const marks = useMemo(() => {
    const byId = new Map<string, EntryMarks>();
    for (const group of groups) {
      group.entries.forEach((entry, at) => {
        const found = group.marks[at];
        if (found) byId.set(entry.id, found);
      });
    }
    return byId;
  }, [groups]);
  // a highlighted row going away leaves none; Enter must not run a row nobody picked
  const current = hits.findIndex((entry) => entry.id === chosen);
  const first = hits[0];
  if (chosen === null && first) setChosen(first.id);
  const highlighted = hits[current]?.ticketKey;
  const previewKey = useSettled(wide ? highlighted : undefined, PREVIEW_DELAY_MS);
  const showPreview = wide && highlighted !== undefined && previewKey !== undefined;
  const optionId = (index: number) => `${id}-option-${String(index)}`;
  const activeId = current >= 0 ? optionId(current) : undefined;

  useEffect(() => {
    if (activeId === undefined) return;
    listRef.current?.querySelector(`[id="${activeId}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [activeId]);

  function choose(entry: PaletteEntry) {
    const { target } = entry;
    if (target.kind === 'go') {
      // closed first: a guard of the page left may ask before the address changes
      onClose();
      void navigate(target.to, target.state ? { state: target.state } : undefined);
      return;
    }
    if (target.kind === 'ticket') {
      onClose();
      void thisTicket?.run(target.action);
      return;
    }
    if (!commands.busy) commands.run(target.command, { onSuccess: onClose });
  }

  function move(step: number) {
    // with no row highlighted, Down starts at the top and Up at the bottom
    const from = current >= 0 ? current : step > 0 ? -1 : 0;
    const next = hits[(from + step + hits.length) % hits.length];
    if (next) setChosen(next.id);
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Backspace' && query === '' && scope !== null) {
      event.preventDefault();
      setScope(null);
      setChosen(null);
      return;
    }
    if (hits.length === 0) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      move(1);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      move(-1);
    }
  }

  // index of the first option of each group in the list the keys move through
  const starts: number[] = [];
  let count = 0;
  for (const group of groups) {
    starts.push(count);
    count += group.entries.length;
  }
  const more = groups.some((group) => group.more);
  // the way to the search page is no result
  const counted = hits.filter((entry) => entry.group !== 'everywhere').length;
  // the daemon has not answered the words yet
  const textWaiting = wanted !== '' && (asked === '' || text.isPending);
  const resultCount = `${String(counted)} ${counted === 1 ? 'result' : 'results'}`;

  return (
    <Dialog
      labelledBy={`${id}-title`}
      className={wide ? 'panel db-modal palette palette-wide' : 'panel db-modal palette'}
      onEscape={onClose}
      onSubmit={(event) => {
        event.preventDefault();
        const entry = hits[current];
        if (entry) choose(entry);
      }}
    >
      <h2 id={`${id}-title`} className="visually-hidden">
        Search and commands
      </h2>
      <label className="palette-input">
        <SearchIcon />
        {scope && (
          <span className="palette-scope" aria-hidden="true">
            {SCOPE_TITLES[scope]}
          </span>
        )}
        <span className="visually-hidden">Search boards, tickets, settings and actions</span>
        <input
          type="search"
          role="combobox"
          autoComplete="off"
          spellCheck={false}
          maxLength={QUERY_MAX}
          aria-expanded={hits.length > 0}
          aria-controls={`${id}-list`}
          aria-autocomplete="list"
          aria-activedescendant={activeId}
          aria-describedby={`${id}-help`}
          placeholder="Search boards, tickets, settings and actions"
          value={query}
          onChange={(event) => {
            const { value } = event.target;
            const prefixed = scope === null ? SCOPE_PREFIX[value.charAt(0)] : undefined;
            if (prefixed) setScope(prefixed);
            setQuery(prefixed ? value.slice(1) : value);
            setChosen(null);
          }}
          onKeyDown={onKeyDown}
        />
      </label>
      <FormError message={problemMessage(commands.error, {}, 'The dispatcher request failed.')} />
      <div className={showPreview ? 'palette-body has-preview' : 'palette-body'}>
        <div
          ref={listRef}
          role="listbox"
          id={`${id}-list`}
          aria-label="Results"
          className="palette-list"
          hidden={hits.length === 0}
        >
          {groups.map((group, position) => (
            <div
              role="group"
              aria-label={GROUP_TITLES[group.group]}
              key={group.group}
              className="palette-group"
            >
              <div className="palette-group-title" aria-hidden="true">
                {GROUP_TITLES[group.group]}
              </div>
              {group.entries.map((entry, offset) => {
                const at = (starts[position] ?? 0) + offset;
                return (
                  <div
                    key={entry.id}
                    id={optionId(at)}
                    role="option"
                    aria-label={[
                      entry.label,
                      entry.key,
                      entry.detail,
                      entry.snippet === undefined
                        ? undefined
                        : snippetParts(entry.snippet)
                            .map((part) => part.text)
                            .join(''),
                    ]
                      .filter(Boolean)
                      .join(' ')}
                    aria-selected={at === current}
                    aria-disabled={entry.target.kind === 'dispatcher' && commands.busy}
                    className={at === current ? 'palette-option active' : 'palette-option'}
                    onMouseMove={() => {
                      if (at !== current) setChosen(entry.id);
                    }}
                    // the focus stays in the field for the keys after a click
                    onMouseDown={(event) => {
                      event.preventDefault();
                    }}
                    onClick={() => {
                      choose(entry);
                    }}
                  >
                    <span className="palette-option-label">
                      {markRanges(entry.label, marks.get(entry.id)?.label ?? [])}
                    </span>
                    {(Boolean(entry.key) || Boolean(entry.detail)) && (
                      <span className="palette-option-context">
                        {entry.key && (
                          <span className="palette-option-key mono">
                            {markRanges(entry.key, marks.get(entry.id)?.key ?? [])}
                          </span>
                        )}
                        {entry.detail && (
                          <span className="palette-option-detail">
                            {markRanges(entry.detail, marks.get(entry.id)?.detail ?? [])}
                          </span>
                        )}
                      </span>
                    )}
                    {entry.snippet !== undefined && (
                      <span className="palette-option-snippet">
                        <Snippet text={entry.snippet} />
                      </span>
                    )}
                  </div>
                );
              })}
              {group.more && (
                <div className="palette-more muted" aria-hidden="true">
                  More {GROUP_TITLES[group.group].toLowerCase()} match; narrow the search.
                </div>
              )}
            </div>
          ))}
        </div>
        {showPreview && <TicketPreview ticketKey={previewKey} />}
        {searching && counted === 0 && !tickets.loading && !textWaiting && (
          <p className="palette-empty muted">Nothing found.</p>
        )}
      </div>
      {tickets.failed && <p className="form-error">Could not load the tickets of every board.</p>}
      {textFailed && <p className="form-error">Could not search the text.</p>}
      <footer className="palette-footer">
        <span role="status">
          {searching &&
            (tickets.loading
              ? 'Loading tickets...'
              : asked !== '' && text.isPending
                ? 'Searching the text...'
                : `${scope ? `${SCOPE_TITLES[scope]} only: ` : ''}${resultCount}${more ? ', more match a narrower search' : ''}`)}
        </span>
        <span className="palette-help" id={`${id}-help`}>
          Tickets show after typing. <kbd>&uarr;</kbd> <kbd>&darr;</kbd> Select <kbd>Enter</kbd>{' '}
          Open <kbd>Esc</kbd> Close
        </span>
      </footer>
    </Dialog>
  );
}
