import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { useCallback, useId, useMemo, useState, type SubmitEvent } from 'react';
import { useSearchParams } from 'react-router';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { useTyped } from '../../shared/lib/useTyped';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { Button, PlainButton } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { SearchIcon } from '../../shared/ui/icons';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { boardsQuery } from '../boards/queries';
import { projectsQuery } from '../projects/queries';
import {
  KIND_LABELS,
  NO_FILTER,
  isFiltering,
  logScope,
  readFilter,
  sameKey,
  scopeOf,
  shownKinds,
  writeFilter,
  type SearchFilter,
} from './filter';
import { HitRow } from './HitRow';
import { LogsSection } from './LogsSection';
import { SEARCH_MESSAGES } from './messages';
import {
  LIMIT_STEPS,
  hitsOf,
  searchQuery,
  type LogHit,
  type SearchHit,
  type SearchKind,
  type SearchRequest,
} from './queries';
import { RunHitDialog } from './RunHitDialog';
import { SearchFilters } from './SearchFilters';
import './search.css';

const FIRST_LIMIT = LIMIT_STEPS[0] ?? 20;
const LAST_LIMIT = LIMIT_STEPS.at(-1) ?? FIRST_LIMIT;

function hitCount(count: number): string {
  return `${String(count)} ${count === 1 ? 'hit' : 'hits'}`;
}

interface Group {
  kind: SearchKind;
  hits: SearchHit[];
}

function HitGroup({
  group,
  more,
  atEnd,
  busy,
  onMore,
  onOpenRun,
}: {
  group: Group;
  // the daemon had more hits of this kind than it sent
  more: boolean;
  // the limit cannot grow any further
  atEnd: boolean;
  busy: boolean;
  onMore: () => void;
  onOpenRun: (hit: SearchHit) => void;
}) {
  const id = useId();
  const label = KIND_LABELS[group.kind];
  return (
    <section className="search-group" aria-labelledby={id}>
      <div className="search-group-head">
        <h2 id={id}>{label}</h2>
        <Badge size="sm">{`${String(group.hits.length)}${more ? '+' : ''}`}</Badge>
      </div>
      <ul className="search-hits" aria-label={`${label} found`}>
        {group.hits.map((hit) => (
          <HitRow key={hit.id} hit={hit} onOpenRun={onOpenRun} />
        ))}
      </ul>
      {more && !atEnd && (
        <Button type="button" disabled={busy} onClick={onMore}>
          Show more <span className="visually-hidden">{label.toLowerCase()}</span>
        </Button>
      )}
      {more && atEnd && (
        <p className="muted">Showing the first {LAST_LIMIT}. Narrow the search to see the rest.</p>
      )}
    </section>
  );
}

// Whether a refusal is the person's to fix, so asking again would give the same answer.
function isRefusal(error: unknown): boolean {
  return error instanceof ApiProblemError && error.status < 500;
}

// Text of tickets, questions, notes and runs, and on request the output of runs.
export function SearchPage() {
  const [params, setParams] = useSearchParams();
  const filter = useMemo(() => readFilter(params), [params]);
  const setFilter = useCallback(
    (next: SearchFilter) => {
      setParams((prev) => writeFilter(prev, next), { replace: true });
    },
    [setParams],
  );
  const [text, setText] = useTyped(filter.q, (next) => {
    setFilter({ ...filter, q: next });
  });
  const projects = useQuery(projectsQuery());
  const boards = useQuery(boardsQuery());
  const [filtersOpen, setFiltersOpen] = useState(() => isFiltering(filter));
  const [run, setRun] = useState<{ runId: string; title: string } | null>(null);
  const filtersId = useId();

  const q = filter.q.trim();
  const project = projects.data?.find((candidate) => sameKey(candidate.key, filter.project));
  const named = filter.project !== '';
  const waiting = named && projects.isPending;
  const unknown = named && projects.isSuccess && project === undefined;
  const unreadable = named && projects.isError;
  const scope = scopeOf(filter, project?.id ?? '');

  // the limit grows with "Show more" and starts over when the words or a filter change
  const base = JSON.stringify({ q, kinds: filter.kinds, scope });
  const [grown, setGrown] = useState({ base, limit: FIRST_LIMIT });
  const limit = grown.base === base ? grown.limit : FIRST_LIMIT;
  const request: SearchRequest = { q, kinds: filter.kinds, ...scope, limit };
  const ready = q !== '' && !waiting && !unknown && !unreadable;
  const answer = useQuery({
    ...searchQuery(request),
    enabled: ready,
    placeholderData: keepPreviousData,
  });

  const kinds = shownKinds(filter);
  const groups: Group[] = kinds
    .map((kind) => ({ kind, hits: hitsOf(answer.data, kind) }))
    .filter((group) => group.hits.length > 0);
  const total = groups.reduce((sum, group) => sum + group.hits.length, 0);
  const more = answer.data?.more ?? [];
  const failure = problemMessage(answer.error, SEARCH_MESSAGES, 'The search failed.');
  const nextLimit = LIMIT_STEPS.find((step) => step > limit) ?? LAST_LIMIT;

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    setFilter({ ...filter, q: text });
  }

  function openRun(hit: SearchHit) {
    setRun({ runId: hit.id, title: hit.key ? `Run of ${hit.key}` : `Run: ${hit.title}` });
  }

  function openLogRun(hit: LogHit) {
    setRun({
      runId: hit.runId,
      title: hit.subjectKey ? `Run of ${hit.subjectKey}` : `Run: ${hit.title}`,
    });
  }

  let body;
  if (q === '') {
    body = (
      <EmptyState
        icon={<SearchIcon />}
        title="Search the text of your work"
        hint="Tickets with their comments, questions, notes and runs are searched. Every word has to occur in one of them."
      />
    );
  } else if (unknown) {
    body = <Alert tone="warning" title={`No project has the key ${filter.project}.`} />;
  } else if (unreadable) {
    body = (
      <Alert
        tone="danger"
        title="Could not load the projects."
        onRetry={() => {
          void projects.refetch();
        }}
      />
    );
  } else if (waiting || answer.isPending) {
    body = (
      <SkeletonGroup label="hits" className="skeleton-stack">
        <Skeleton variant="block" height="64px" />
        <Skeleton variant="block" height="64px" />
        <Skeleton variant="block" height="64px" />
      </SkeletonGroup>
    );
  } else if (answer.isError && answer.data === undefined) {
    body = (
      <Alert
        tone="danger"
        title={failure ?? 'The search failed.'}
        {...(isRefusal(answer.error)
          ? {}
          : {
              onRetry: () => {
                void answer.refetch();
              },
            })}
      />
    );
  } else if (total === 0) {
    body = (
      <EmptyState
        icon={<SearchIcon />}
        title="Nothing found"
        hint="Use fewer words, or loosen a filter."
        action={
          isFiltering(filter) && !filtersOpen ? (
            <PlainButton
              onClick={() => {
                setFilter({ ...NO_FILTER, q: filter.q });
              }}
            >
              Clear filters
            </PlainButton>
          ) : undefined
        }
      />
    );
  } else {
    body = (
      <>
        {answer.isError && <Alert tone="danger" title={failure ?? 'The search failed.'} />}
        {groups.map((group) => (
          <HitGroup
            key={group.kind}
            group={group}
            more={more.includes(group.kind)}
            atEnd={limit >= LAST_LIMIT}
            busy={answer.isFetching}
            onMore={() => {
              setGrown({ base, limit: nextLimit });
            }}
            onOpenRun={openRun}
          />
        ))}
      </>
    );
  }

  return (
    <div className="page search-page">
      <h1 className="page-title">Search</h1>
      <form className="search-bar" role="search" aria-label="Search" onSubmit={submit}>
        <label className="search-field">
          <SearchIcon />
          <span className="visually-hidden">Words to search for</span>
          <input
            type="search"
            autoComplete="off"
            spellCheck={false}
            // the same cap as the daemon's
            maxLength={500}
            autoFocus={filter.q === ''}
            placeholder="Search tickets, questions, notes and runs"
            value={text}
            onChange={(event) => {
              setText(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.key === 'Escape' && text !== '') {
                event.stopPropagation();
                setText('');
              }
            }}
          />
        </label>
        <Button
          type="button"
          className={filtersOpen ? 'on' : ''}
          aria-expanded={filtersOpen}
          aria-controls={filtersId}
          onClick={() => {
            setFiltersOpen(!filtersOpen);
          }}
        >
          {isFiltering(filter) ? 'Filters (on)' : 'Filters'}
        </Button>
        <Button type="submit" variant="primary">
          Search
        </Button>
      </form>
      <div id={filtersId} hidden={!filtersOpen}>
        {filtersOpen && (
          <SearchFilters
            filter={filter}
            projects={projects.data ?? []}
            boards={boards.data ?? []}
            onChange={setFilter}
          />
        )}
      </div>
      <p className="search-summary muted" role="status">
        {ready && answer.isFetching && 'Searching...'}
        {ready &&
          !answer.isFetching &&
          answer.data !== undefined &&
          total > 0 &&
          `${hitCount(total)}${more.length > 0 ? ', more of some kinds' : ''}`}
      </p>
      <div className="search-results" aria-busy={ready && answer.isFetching}>
        {body}
      </div>
      {q !== '' && kinds.includes('run') && !unknown && !unreadable && !waiting && (
        <LogsSection request={{ q, scope: logScope(scope) }} onOpenRun={openLogRun} />
      )}
      {run && (
        <RunHitDialog
          runId={run.runId}
          title={run.title}
          onClose={() => {
            setRun(null);
          }}
        />
      )}
    </div>
  );
}
