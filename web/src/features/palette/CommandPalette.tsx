import { useQueries, useQuery, type UseQueryResult } from '@tanstack/react-query';
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from 'react';
import { useNavigate } from 'react-router';
import { problemMessage } from '../../shared/api/problemMessage';
import { queryWords } from '../../shared/lib/words';
import { FormError } from '../../shared/ui/FormError';
import { SearchIcon } from '../../shared/ui/icons';
import { Dialog } from '../../shared/ui/Dialog';
import { boardsQuery, type Board } from '../boards/queries';
import { dispatcherStatusQuery, useDispatcherCommands } from '../dispatcher/statusQueries';
import { cardsQuery, type TicketCard } from '../tickets/queries';
import {
  GROUP_TITLES,
  actionEntries,
  boardEntries,
  pageEntries,
  searchEntries,
  settingsEntries,
  ticketEntries,
  type PaletteEntry,
} from './entries';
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

function markMatches(text: string, pattern: RegExp | null) {
  if (!pattern) return text;
  return text
    .split(pattern)
    .map((part, at) => (at % 2 === 0 ? part : <mark key={at}>{part}</mark>));
}

// Search over boards, tickets, settings and actions; arrows choose, Enter runs, Escape closes.
export function CommandPalette({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate();
  const id = useId();
  const [query, setQuery] = useState('');
  // the highlighted entry, null until the first row of a query is shown
  const [chosen, setChosen] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const boards = useQuery(boardsQuery());
  const status = useQuery(dispatcherStatusQuery());
  const commands = useDispatcherCommands();
  const words = useMemo(() => queryWords(query), [query]);
  const pattern = useMemo(() => {
    if (words.length === 0) return null;
    const literals = [...new Set(words)]
      .sort((a, b) => b.length - a.length)
      .map((word) => word.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&'));
    return new RegExp('(' + literals.join('|') + ')', 'iu');
  }, [words]);
  const boardList = boards.data ?? NO_BOARDS;
  const tickets = useTicketSearch(boardList, words.length > 0);

  const entries = useMemo(
    () => [
      ...actionEntries(boardList.length > 0, status.data),
      ...STATIC_ENTRIES,
      ...boardEntries(boardList),
    ],
    [boardList, status.data],
  );
  const groups = useMemo(
    () => searchEntries(words.length > 0 ? [...entries, ...tickets.entries] : entries, words),
    [entries, tickets.entries, words],
  );
  const hits = groups.flatMap((group) => group.entries);
  // a highlighted row going away leaves none; Enter must not run a row nobody picked
  const current = hits.findIndex((entry) => entry.id === chosen);
  const first = hits[0];
  if (chosen === null && first) setChosen(first.id);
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
      void navigate(target.to);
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
  const resultCount = `${String(hits.length)} ${hits.length === 1 ? 'result' : 'results'}`;

  return (
    <Dialog
      labelledBy={`${id}-title`}
      className="panel db-modal palette"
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
            setQuery(event.target.value);
            setChosen(null);
          }}
          onKeyDown={onKeyDown}
        />
      </label>
      <FormError message={problemMessage(commands.error, {}, 'The dispatcher request failed.')} />
      <div className="palette-body">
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
                    aria-label={[entry.label, entry.key, entry.detail].filter(Boolean).join(' ')}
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
                      {markMatches(entry.label, pattern)}
                    </span>
                    {(Boolean(entry.key) || Boolean(entry.detail)) && (
                      <span className="palette-option-context">
                        {entry.key && (
                          <span className="palette-option-key mono">
                            {markMatches(entry.key, pattern)}
                          </span>
                        )}
                        {entry.detail && (
                          <span className="palette-option-detail">
                            {markMatches(entry.detail, pattern)}
                          </span>
                        )}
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
        {words.length > 0 && hits.length === 0 && !tickets.loading && (
          <p className="palette-empty muted">Nothing found.</p>
        )}
      </div>
      {tickets.failed && <p className="form-error">Could not load the tickets of every board.</p>}
      <footer className="palette-footer">
        <span role="status">
          {words.length > 0 &&
            (tickets.loading
              ? 'Loading tickets...'
              : `${resultCount}${more ? ', more match a narrower search' : ''}`)}
        </span>
        <span className="palette-help" id={`${id}-help`}>
          Tickets show after typing. <kbd>&uarr;</kbd> <kbd>&darr;</kbd> Select <kbd>Enter</kbd>{' '}
          Open <kbd>Esc</kbd> Close
        </span>
      </footer>
    </Dialog>
  );
}
