import { useQuery } from '@tanstack/react-query';
import { useEffect, useEffectEvent, useRef, useState } from 'react';
import { PlainButton } from '../../shared/ui/Button';
import { SearchIcon } from '../../shared/ui/icons';
import { Select } from '../../shared/ui/Select';
import { boardsQuery } from '../boards/queries';
import { useShortcut } from '../palette/shortcuts';
import {
  KIND_LABELS,
  KINDS,
  NO_FILTER,
  isFiltering,
  sameKey,
  searchesAllAreas,
  type MemoryFilter,
} from './filter';

export const TYPING_DEBOUNCE_MS = 200;

// A typed value goes to the address after a pause; a value changed from outside replaces it.
function useTyped(value: string, commit: (next: string) => void): [string, (next: string) => void] {
  const [text, setText] = useState(value);
  const [sent, setSent] = useState(value);
  const [seen, setSeen] = useState(value);
  if (value !== seen) {
    setSeen(value);
    if (value !== sent) {
      setSent(value);
      setText(value);
    }
  }
  const send = useEffectEvent((next: string) => {
    setSent(next);
    commit(next);
  });
  useEffect(() => {
    if (text === sent) return undefined;
    const timer = window.setTimeout(() => {
      send(text);
    }, TYPING_DEBOUNCE_MS);
    return () => {
      window.clearTimeout(timer);
    };
  }, [text, sent]);
  return [text, setText];
}

// Search words, kind, board and tag inside an area; the address holds them for other views.
export function MemoryFilters({
  filter,
  onChange,
  onEnterList,
}: {
  filter: MemoryFilter;
  onChange: (filter: MemoryFilter) => void;
  // Down in the search box goes to the list; false when the list has no row to go to
  onEnterList: () => boolean;
}) {
  const boards = useQuery(boardsQuery());
  const search = useRef<HTMLInputElement>(null);
  const [q, setQ] = useTyped(filter.q, (next) => {
    onChange({ ...filter, q: next });
  });
  const [tag, setTag] = useTyped(filter.tag, (next) => {
    onChange({ ...filter, tag: next });
  });
  useShortcut({
    keys: 'f',
    label: 'Search memory',
    group: 'General',
    run: () => {
      search.current?.focus();
      search.current?.select();
    },
  });
  // the boards of the open project; a board narrows the area
  const boardOptions = (boards.data ?? [])
    .filter((board) => sameKey(board.projectKey, filter.project))
    .map((board) => ({ value: board.id, label: board.name }));
  return (
    <div className="mem-filters" role="search" aria-label="Memory filter">
      <label className="mem-search">
        <SearchIcon />
        <input
          ref={search}
          type="search"
          aria-label="Search memory"
          placeholder="Search memory"
          value={q}
          onChange={(event) => {
            setQ(event.target.value);
          }}
          onKeyDown={(event) => {
            if (event.key === 'Escape' && q !== '') {
              event.stopPropagation();
              setQ('');
            } else if (
              event.key === 'ArrowDown' &&
              !event.altKey &&
              !event.ctrlKey &&
              !event.metaKey &&
              !event.shiftKey &&
              onEnterList()
            ) {
              event.preventDefault();
            }
          }}
        />
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={filter.all}
          onChange={(event) => {
            onChange({ ...filter, all: event.target.checked });
          }}
        />
        <span>All areas</span>
      </label>
      <Select
        aria-label="Kind"
        value={filter.kind}
        options={[
          { value: '', label: 'Kind: all' },
          ...KINDS.map((kind) => ({ value: kind, label: KIND_LABELS[kind] })),
        ]}
        onChange={(kind) => {
          onChange({ ...filter, kind: KINDS.find((known) => known === kind) ?? '' });
        }}
      />
      {filter.project !== '' && (
        <Select
          aria-label="Board"
          // a board narrows one area; a search over every area has none
          disabled={searchesAllAreas(filter)}
          value={filter.board}
          options={[{ value: '', label: 'Board: all' }, ...boardOptions]}
          onChange={(board) => {
            onChange({ ...filter, board });
          }}
        />
      )}
      <label className="mem-tag">
        <input
          type="search"
          aria-label="Tag"
          placeholder="Tag"
          value={tag}
          onChange={(event) => {
            setTag(event.target.value);
          }}
        />
      </label>
      {(isFiltering(filter) || q !== '' || tag !== '') && (
        <PlainButton
          variant="ghost"
          onClick={() => {
            setQ('');
            setTag('');
            onChange({ ...NO_FILTER, state: filter.state, project: filter.project });
          }}
        >
          Clear
        </PlainButton>
      )}
    </div>
  );
}
