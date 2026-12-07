import { useId } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Snippet } from '../../shared/lib/snippet';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { KIND_TITLES } from '../runs/format';
import { SEARCH_MESSAGES, STOP_TEXTS } from './messages';
import { useLogSearch, type LogHit, type LogRequest } from './queries';

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'medium' });

function plural(count: number, one: string, many: string): string {
  return `${String(count)} ${count === 1 ? one : many}`;
}

function LogRow({ hit, onOpen }: { hit: LogHit; onOpen: (hit: LogHit) => void }) {
  return (
    <li>
      <button
        type="button"
        className="search-hit"
        onClick={() => {
          onOpen(hit);
        }}
      >
        <span className="search-hit-head">
          {hit.subjectKey && <span className="search-hit-name mono">{hit.subjectKey}</span>}
          <span className="search-hit-title">{hit.title}</span>
          {hit.runKind && <Badge size="sm">{KIND_TITLES[hit.runKind]}</Badge>}
        </span>
        <span className="search-hit-text">
          <span className="search-hit-field">Line {hit.seq}</span> <Snippet text={hit.snippet} />
        </span>
        {hit.at !== null && hit.at !== undefined && (
          <span className="search-hit-meta muted">
            <time dateTime={new Date(hit.at).toISOString()}>{WHEN.format(hit.at)}</time>
          </span>
        )}
      </button>
    </li>
  );
}

// The output of runs holds text of its own; reading it takes time, so it waits for a click.
export function LogsSection({
  request,
  onOpenRun,
}: {
  request: LogRequest;
  onOpenRun: (hit: LogHit) => void;
}) {
  const id = useId();
  const search = useLogSearch(request);
  const { pages } = search;
  const last = pages.at(-1);
  const hits = pages.flatMap((page) => page.items);
  const skipped = pages.reduce((sum, page) => sum + page.skippedRuns, 0);
  const error = problemMessage(
    search.error,
    SEARCH_MESSAGES,
    'The output of the runs could not be searched.',
  );
  return (
    <section className="search-group" aria-labelledby={`${id}-title`} aria-busy={search.pending}>
      <div className="search-group-head">
        <h2 id={`${id}-title`}>Logs</h2>
        {pages.length > 0 && <Badge size="sm">{hits.length}</Badge>}
      </div>
      {last === undefined && (
        <div className="search-logs-ask">
          <p className="muted">
            Looks through the output of runs, newest run first. It reads files, so it starts when
            you ask.
          </p>
          <Button
            type="button"
            disabled={search.pending}
            onClick={() => {
              search.run();
            }}
          >
            {search.pending ? 'Searching the logs...' : 'Search the logs'}
          </Button>
        </div>
      )}
      <FormError message={error} />
      {hits.length > 0 && (
        <ul className="search-hits" aria-label="Log hits">
          {hits.map((hit) => (
            <LogRow key={`${hit.runId}:${String(hit.seq)}`} hit={hit} onOpen={onOpenRun} />
          ))}
        </ul>
      )}
      {last !== undefined && (
        <div className="search-logs-end">
          <p className="muted" role="status">
            {hits.length === 0 ? 'No line holds every word so far. ' : ''}
            {STOP_TEXTS[last.stoppedBy]}
            {skipped > 0 &&
              ` ${plural(skipped, 'run was', 'runs were')} skipped, as their output is gone or unreadable.`}
          </p>
          <div className="search-logs-actions">
            {last.before !== null && last.before !== undefined && (
              <Button
                type="button"
                disabled={search.pending}
                onClick={() => {
                  search.run(last.before ?? undefined);
                }}
              >
                {search.pending ? 'Searching further...' : 'Search further'}
              </Button>
            )}
            <Button
              type="button"
              variant="ghost"
              disabled={search.pending}
              onClick={() => {
                search.run();
              }}
            >
              Search again
            </Button>
          </div>
        </div>
      )}
    </section>
  );
}
