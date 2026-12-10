import { useQuery, type UseQueryResult } from '@tanstack/react-query';
import { Link } from 'react-router';
import { ApiProblemError } from '../../shared/api/errors';
import { Alert } from '../../shared/ui/Alert';
import { useDebounced } from '../../shared/lib/useDebounced';
import { markFirst } from './docMarks';
import { SEARCH_HITS_MAX, docSearchQuery, type DocHit, type DocSearch } from './queries';

export const SEARCH_DEBOUNCE_MS = 250;
export const SEARCH_MIN_CHARS = 2;
export const SEARCH_MAX_CHARS = 200;

// What the daemon is asked: the text without outer blanks, or null while it is too short.
export function searchTerm(text: string): string | null {
  const term = text.trim();
  return Array.from(term).length >= SEARCH_MIN_CHARS ? term : null;
}

export interface DocSearchRun {
  // null when nothing is searched for
  term: string | null;
  query: UseQueryResult<DocSearch>;
  // the typed text is too short to search for
  short: boolean;
  // the person is still typing
  typing: boolean;
}

// The search for the typed text, asked for after a pause and never below two characters.
export function useDocSearch(
  projectId: string,
  boardId: string,
  text: string,
  active: boolean,
): DocSearchRun {
  const settled = useDebounced(text, SEARCH_DEBOUNCE_MS);
  const typed = searchTerm(text);
  // a text that has become too short stops the search at once
  const term = active && typed !== null ? searchTerm(settled) : null;
  const query = useQuery({
    ...docSearchQuery(projectId, boardId, term ?? ''),
    enabled: term !== null,
  });
  return { term, query, short: typed === null, typing: active && settled !== text };
}

// The message of the field the daemon refused, shown under the search field.
export function searchFieldMessage(error: unknown): string | undefined {
  if (!(error instanceof ApiProblemError) || error.code !== 'doc-query-invalid') return undefined;
  return error.fields.find((field) => field.field === 'q')?.message ?? error.detail;
}

function Excerpt({ hit, term }: { hit: DocHit; term: string }) {
  const marked = markFirst(hit.excerpt, term);
  if (marked === null) return <>{hit.excerpt}</>;
  return (
    <>
      {marked.before}
      <mark>{marked.hit}</mark>
      {marked.after}
    </>
  );
}

function statusText({ term, query, short, typing }: DocSearchRun): string {
  if (short) return `Type at least ${String(SEARCH_MIN_CHARS)} characters.`;
  if (term === null || typing || query.isFetching) return 'Searching...';
  if (query.data === undefined) return '';
  const count = query.data.items.length;
  if (count === 0) return 'No hits.';
  return `${String(count)} ${count === 1 ? 'hit' : 'hits'}`;
}

// The hits of a search as links; a hit opens its document with the term to mark.
export function DocSearchResults({
  run,
  href,
  open,
  onNavigate,
}: {
  run: DocSearchRun;
  href: (path: string, term: string) => string;
  // the document and the marked term the address names
  open: { path: string | null; term: string | null };
  // a hit was chosen
  onNavigate?: () => void;
}) {
  const { term, query } = run;
  const refused = searchFieldMessage(query.error) !== undefined;
  const hits = term === null ? [] : (query.data?.items ?? []);
  return (
    <div className="docs-search">
      <p role="status" className="docs-search-status muted">
        {refused ? '' : statusText(run)}
      </p>
      {query.isError && !refused && term !== null && (
        <Alert
          tone="danger"
          title="Could not search the documents."
          onRetry={() => {
            void query.refetch();
          }}
        />
      )}
      {term !== null && hits.length > 0 && (
        <ul className="docs-hits" aria-label="Search hits">
          {hits.map((hit) => (
            <li key={`${hit.path}:${String(hit.line)}`}>
              <Link
                to={href(hit.path, term)}
                className="docs-hit"
                aria-current={hit.path === open.path && term === open.term ? 'page' : undefined}
                onClick={onNavigate}
              >
                <span className="docs-hit-where mono">{`${hit.path}:${String(hit.line)}`}</span>
                <span className="docs-hit-text">
                  <Excerpt hit={hit} term={term} />
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
      {term !== null && query.data?.truncated === true && (
        <p className="muted docs-note">{`Showing the first ${String(SEARCH_HITS_MAX)} hits.`}</p>
      )}
    </div>
  );
}
