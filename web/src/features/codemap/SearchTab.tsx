import { useQuery } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Input } from '../../shared/ui/Input';
import { siteRef } from './deps';
import { KindLabel, ListFailed, ListSkeleton } from './parts';
import { SEARCH_LIMIT, symbolsQuery, type CodeSymbol } from './queries';
import { WindowedList } from './WindowedList';

const ROW = 64;
// A search starts this long after the last key.
const TYPING_MS = 250;
// the daemon takes no longer text
const SEARCH_TEXT_MAX = 200;

function SymbolRow({
  symbol,
  selected,
  onSelect,
}: {
  symbol: CodeSymbol;
  selected: boolean;
  onSelect: (ref: string) => void;
}) {
  return (
    <button
      type="button"
      className={selected ? 'cm-row on' : 'cm-row'}
      aria-current={selected ? 'true' : undefined}
      onClick={() => {
        onSelect(siteRef(symbol));
      }}
    >
      <span className="cm-row-head">
        <KindLabel>{symbol.kind}</KindLabel>
        <span className="cm-path">{symbol.qualifiedName}</span>
      </span>
      <span className="cm-meta">{siteRef(symbol)}</span>
      {symbol.signature !== '' && <code className="cm-sig">{symbol.signature}</code>}
    </button>
  );
}

// A search of the symbols by name; the text of it lives in the address.
export function SearchTab({
  projectId,
  repository,
  query,
  selected,
  onQuery,
  onSelect,
}: {
  projectId: string;
  repository: string;
  query: string;
  selected: string;
  onQuery: (text: string) => void;
  onSelect: (ref: string) => void;
}) {
  const [draft, setDraft] = useState(query);
  const [seen, setSeen] = useState(query);
  // the text this tab put into the address itself
  const [sent, setSent] = useState(query);
  // another address brings its own text; the text typed here is kept while it is on its way
  if (seen !== query) {
    setSeen(query);
    if (query !== sent) {
      setSent(query);
      setDraft(query);
    }
  }
  useEffect(() => {
    if (draft === query) return undefined;
    const timer = setTimeout(() => {
      setSent(draft);
      onQuery(draft);
    }, TYPING_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [draft, query, onQuery]);
  const text = query.trim().slice(0, SEARCH_TEXT_MAX);
  const found = useQuery({ ...symbolsQuery(projectId, repository, text), enabled: text !== '' });
  return (
    <>
      <div className="cm-search">
        <Input
          type="search"
          value={draft}
          placeholder="Search symbols by name"
          aria-label="Search symbols"
          onChange={(text) => {
            setDraft(text.slice(0, SEARCH_TEXT_MAX));
          }}
        />
      </div>
      {text === '' ? (
        <EmptyState
          title="Search the symbols of this repository."
          hint="A name or a part of a qualified name finds types, functions and methods."
        />
      ) : found.status === 'pending' ? (
        <ListSkeleton label="symbols" />
      ) : found.status === 'error' ? (
        <ListFailed
          error={found.error}
          what="the symbols"
          onRetry={() => {
            void found.refetch();
          }}
        />
      ) : found.data.symbols.length === 0 ? (
        <EmptyState title={`No symbol matches "${text}".`} hint="Try a shorter part of the name." />
      ) : (
        <>
          <WindowedList
            items={found.data.symbols}
            itemKey={(symbol) => String(symbol.id)}
            estimate={ROW}
            label="Symbols"
            renderItem={(symbol) => (
              <SymbolRow
                symbol={symbol}
                selected={selected === siteRef(symbol)}
                onSelect={onSelect}
              />
            )}
          />
          {found.data.more && (
            <p className="cm-note">
              More than {String(SEARCH_LIMIT)} symbols match; narrow the search to see the rest.
            </p>
          )}
        </>
      )}
    </>
  );
}
