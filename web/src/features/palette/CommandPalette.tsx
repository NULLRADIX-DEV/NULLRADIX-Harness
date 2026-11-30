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
import { Modal } from '../board/Modal';
import { boardsQuery, type Board } from '../boards/queries';
import {
  dispatcherStatusQuery,
  usePauseDispatcher,
  useResumeDispatcher,
  useRunDispatcherPass,
  useSetDispatcherEnabled,
} from '../dispatcher/statusQueries';
import { ticketsQuery, type Ticket } from '../tickets/queries';
import {
  GROUP_TITLES,
  actionEntries,
  boardEntries,
  pageEntries,
  searchEntries,
  settingsEntries,
  ticketEntries,
  type DispatcherCommand,
  type PaletteEntry,
} from './entries';
import './palette.css';

// Longer text finds nothing the shorter one would not.
export const QUERY_MAX = 200;

const STATIC_ENTRIES = [...pageEntries(), ...settingsEntries()];

interface Callbacks {
  onSuccess: () => void;
  onError: (error: Error) => void;
}

// The mutations of the dispatcher buttons; the daemon decides who may use them.
function useDispatcherCommands() {
  const setEnabled = useSetDispatcherEnabled();
  const pause = usePauseDispatcher();
  const resume = useResumeDispatcher();
  const pass = useRunDispatcherPass();
  const busy = [setEnabled, pause, resume, pass].some((mutation) => mutation.isPending);
  function run(command: DispatcherCommand, callbacks: Callbacks) {
    switch (command) {
      case 'enable':
      case 'disable':
        setEnabled.mutate(command === 'enable', callbacks);
        return;
      case 'pause':
        pause.mutate(undefined, callbacks);
        return;
      case 'resume':
        resume.mutate(undefined, callbacks);
        return;
      case 'pass':
        pass.mutate(undefined, callbacks);
        return;
    }
  }
  return { busy, run };
}

interface TicketSearch {
  entries: PaletteEntry[];
  loading: boolean;
  failed: boolean;
}

// Tickets come from the list of each board; they load only once the query has a word.
function useTicketSearch(boards: readonly Board[], enabled: boolean): TicketSearch {
  const combine = useCallback(
    (results: UseQueryResult<Ticket[]>[]): TicketSearch => ({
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
    queries: boards.map((board) => ({ ...ticketsQuery(board.id), enabled })),
    combine,
  });
}

const NO_BOARDS: readonly Board[] = [];

// Search over boards, tickets, settings and actions; Up and Down choose, Enter runs, Escape closes.
export function CommandPalette({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate();
  const id = useId();
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const [failure, setFailure] = useState<Error | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const boards = useQuery(boardsQuery());
  const status = useQuery(dispatcherStatusQuery());
  const commands = useDispatcherCommands();
  const words = useMemo(() => queryWords(query), [query]);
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
  const current = Math.min(active, Math.max(hits.length - 1, 0));
  const optionId = (index: number) => `${id}-option-${String(index)}`;
  const activeId = hits.length > 0 ? optionId(current) : undefined;

  useEffect(() => {
    if (activeId === undefined) return;
    listRef.current?.querySelector(`[id="${activeId}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [activeId]);

  function choose(entry: PaletteEntry) {
    if (commands.busy) return;
    const { target } = entry;
    if (target.kind === 'go') {
      // closed first: a guard of the page left may ask before the address changes
      onClose();
      void navigate(target.to);
      return;
    }
    setFailure(null);
    commands.run(target.command, { onSuccess: onClose, onError: setFailure });
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (hits.length === 0) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      setActive((current + 1) % hits.length);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      setActive((current - 1 + hits.length) % hits.length);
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

  return (
    <Modal
      labelledBy={`${id}-title`}
      className="panel db-modal palette"
      onEscape={onClose}
      onBackdrop={onClose}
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
          placeholder="Search boards, tickets, settings and actions"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setActive(0);
          }}
          onKeyDown={onKeyDown}
        />
      </label>
      <FormError message={problemMessage(failure, {}, 'The dispatcher request failed.')} />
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
                    aria-selected={at === current}
                    className={at === current ? 'palette-option active' : 'palette-option'}
                    onMouseMove={() => {
                      if (at !== current) setActive(at);
                    }}
                    // the focus stays in the field for the keys after a click
                    onMouseDown={(event) => {
                      event.preventDefault();
                    }}
                    onClick={() => {
                      choose(entry);
                    }}
                  >
                    <span className="palette-option-head">
                      {entry.key !== undefined && <span className="mono">{entry.key}</span>}
                      <span className="palette-option-label">{entry.label}</span>
                    </span>
                    {entry.detail !== undefined && entry.detail !== '' && (
                      <span className="palette-option-detail muted">{entry.detail}</span>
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
        {words.length === 0 && (
          <p className="palette-hint muted">
            Type to search tickets too. Up and Down choose, Enter opens, Escape closes.
          </p>
        )}
        {words.length > 0 && tickets.loading && <p className="muted">Loading tickets...</p>}
        {tickets.failed && <p className="form-error">Could not load the tickets of every board.</p>}
        {words.length > 0 && hits.length === 0 && !tickets.loading && (
          <p className="muted">Nothing found.</p>
        )}
        <p className="visually-hidden" role="status">
          {words.length === 0
            ? ''
            : `${String(hits.length)} results${more ? ', more match a narrower search' : ''}`}
        </p>
      </div>
    </Modal>
  );
}
