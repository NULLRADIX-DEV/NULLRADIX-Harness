import { useInfiniteQuery } from '@tanstack/react-query';
import { useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Input } from '../../shared/ui/Input';
import { KindLabel, ListFailed, ListSkeleton, count } from './parts';
import { outlineQuery, type CodeEntry, type CodeOutlineSymbol } from './queries';
import { WindowedList } from './WindowedList';

const ENTRY_ROW = 44;
const SYMBOL_ROW = 40;

export const ROOT = '.';

// The path of an entry inside a folder.
export function joinPath(folder: string, name: string): string {
  return folder === '' || folder === ROOT ? name : `${folder}/${name}`;
}

// The folders above a path, each with the path that opens it; the root comes first.
export function crumbs(path: string): { label: string; path: string }[] {
  const parts = path === '' || path === ROOT ? [] : path.split('/');
  return [
    { label: ROOT, path: ROOT },
    ...parts.map((part, at) => ({ label: part, path: parts.slice(0, at + 1).join('/') })),
  ];
}

// How deep each symbol lies below the ones before it; parents come before their children.
export function depthsOf(symbols: readonly CodeOutlineSymbol[]): number[] {
  const depth = new Map<number, number>();
  return symbols.map((symbol) => {
    const level = symbol.parent == null ? 0 : (depth.get(symbol.parent) ?? -1) + 1;
    depth.set(symbol.id, level);
    return level;
  });
}

function EntryRow({ entry, onOpen }: { entry: CodeEntry; onOpen: (name: string) => void }) {
  return (
    <button
      type="button"
      className="cm-row"
      onClick={() => {
        onOpen(entry.name);
      }}
    >
      <span className="cm-row-head">
        <KindLabel>{entry.folder ? 'folder' : (entry.language ?? 'file')}</KindLabel>
        <span className="cm-path">
          {entry.name}
          {entry.folder ? '/' : ''}
        </span>
        <span className="cm-meta">
          {entry.folder ? `${count(entry.files, 'file')}, ` : ''}
          {count(entry.symbols, 'symbol')}
        </span>
      </span>
    </button>
  );
}

function SymbolRow({
  symbol,
  depth,
  selected,
  onSelect,
}: {
  symbol: CodeOutlineSymbol;
  depth: number;
  selected: boolean;
  onSelect: (line: number) => void;
}) {
  return (
    <button
      type="button"
      className={selected ? 'cm-row cm-symbol on' : 'cm-row cm-symbol'}
      style={{ paddingLeft: `calc(var(--space-3) + ${String(depth)} * var(--space-4))` }}
      aria-current={selected ? 'true' : undefined}
      onClick={() => {
        onSelect(symbol.startLine);
      }}
    >
      <span className="cm-row-head">
        <KindLabel>{symbol.kind}</KindLabel>
        <span className="cm-path">{symbol.signature === '' ? symbol.name : symbol.signature}</span>
        <span className="cm-meta">
          {String(symbol.startLine)}-{String(symbol.endLine)}
        </span>
      </span>
    </button>
  );
}

// The outline of a folder, a file or a symbol; the path of it lives in the address.
export function OutlineTab({
  projectId,
  repository,
  path,
  selected,
  onPath,
  onSelect,
}: {
  projectId: string;
  repository: string;
  path: string;
  // `path:line` of the selected symbol
  selected: string;
  onPath: (path: string) => void;
  onSelect: (ref: string) => void;
}) {
  const shown = path === '' ? ROOT : path;
  const [draft, setDraft] = useState(shown);
  const [seen, setSeen] = useState(shown);
  // another address brings its own path
  if (seen !== shown) {
    setSeen(shown);
    setDraft(shown);
  }
  const list = useInfiniteQuery(outlineQuery(projectId, repository, shown));
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (draft.trim() !== '') onPath(draft.trim());
  }
  const first = list.data?.pages[0]?.outline ?? null;
  const entries = list.data?.pages.flatMap((page) => page.outline?.entries ?? []) ?? [];
  const symbols = first?.symbols ?? [];
  const depths = depthsOf(symbols);
  const missing = list.error instanceof ApiProblemError && list.error.code === 'code-path-unknown';
  return (
    <>
      <form className="cm-path-form" onSubmit={submit}>
        <Input
          value={draft}
          placeholder="A folder, a file or a qualified name"
          aria-label="Path"
          onChange={setDraft}
        />
        <Button type="submit">Open</Button>
      </form>
      <nav className="cm-crumbs" aria-label="Path">
        {crumbs(shown).map((crumb, at, all) => (
          <button
            key={crumb.path}
            type="button"
            className="cm-crumb"
            aria-current={at === all.length - 1 ? 'page' : undefined}
            onClick={() => {
              onPath(crumb.path);
            }}
          >
            {crumb.label}
          </button>
        ))}
      </nav>
      {list.status === 'pending' ? (
        <ListSkeleton label="the outline" />
      ) : missing ? (
        <EmptyState
          title="The map has no such file, folder or symbol."
          hint="Check the path, or search for the name."
        />
      ) : list.data === undefined ? (
        <ListFailed
          error={list.error}
          what="the outline"
          onRetry={() => {
            void list.refetch();
          }}
        />
      ) : first === null || first.kind === 'unknown' ? (
        <EmptyState title="The map has nothing at this path." />
      ) : first.kind === 'folder' ? (
        <>
          <WindowedList
            items={entries}
            itemKey={(entry) => entry.name}
            estimate={ENTRY_ROW}
            label="Files and folders"
            renderItem={(entry) => (
              <EntryRow
                entry={entry}
                onOpen={(name) => {
                  onPath(joinPath(shown, name));
                }}
              />
            )}
          />
          {list.isFetchNextPageError && (
            <ListFailed
              error={list.error}
              what="more entries"
              onRetry={() => {
                void list.fetchNextPage();
              }}
            />
          )}
          {list.hasNextPage && (
            <Button
              type="button"
              className="cm-more"
              disabled={list.isFetchingNextPage}
              onClick={() => {
                void list.fetchNextPage();
              }}
            >
              {list.isFetchingNextPage ? 'Loading...' : 'Load more'}
            </Button>
          )}
        </>
      ) : (
        <>
          {first.symbol != null && (
            <p className="cm-note">
              {first.symbol.kind} {first.symbol.qualifiedName}
              {first.others > 0 ? `; ${String(first.others)} more of that name in other files` : ''}
            </p>
          )}
          {symbols.length === 0 ? (
            <EmptyState title="Nothing is defined below this." />
          ) : (
            <WindowedList
              items={symbols}
              itemKey={(symbol) => String(symbol.id)}
              estimate={SYMBOL_ROW}
              label="Symbols"
              renderItem={(symbol, at) => (
                <SymbolRow
                  symbol={symbol}
                  depth={depths[at] ?? 0}
                  selected={selected === `${first.path}:${String(symbol.startLine)}`}
                  onSelect={(line) => {
                    onSelect(`${first.path}:${String(line)}`);
                  }}
                />
              )}
            />
          )}
          {first.more && (
            <p className="cm-note">
              The outline is cut. Open a type or module inside it by its qualified name.
            </p>
          )}
        </>
      )}
    </>
  );
}
