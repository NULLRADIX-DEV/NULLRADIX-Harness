import { useInfiniteQuery, useQueryClient } from '@tanstack/react-query';
import { useId, useRef, useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { Combobox } from '../../shared/ui/Combobox';
import { FormError } from '../../shared/ui/FormError';
import { Modal } from '../board/Modal';
import { useEveryKeyChoices } from '../knownValues/queries';
import { logQuery, type LogFilter, type LogLevel } from './overviewQueries';

const LEVELS: LogLevel[] = ['debug', 'info', 'warn', 'error'];

function moment(at: number): string {
  return new Date(at).toLocaleString(undefined, {
    dateStyle: 'short',
    timeStyle: 'medium',
  });
}

// The dispatcher log, newest first, in pages; it loads when opened and on Refresh.
export function DispatcherLog({ onClose }: { onClose: () => void }) {
  const titleId = useId();
  const queryClient = useQueryClient();
  const linesRef = useRef<HTMLOListElement>(null);
  const [filter, setFilter] = useState<LogFilter>({ level: 'info', subject: '' });
  const [subject, setSubject] = useState('');
  const keys = useEveryKeyChoices(['tickets', 'questions']);
  const log = useInfiniteQuery(logQuery(filter));
  const lines = log.data?.pages.flatMap((page) => page.items) ?? [];

  return (
    <Modal
      labelledBy={titleId}
      onEscape={onClose}
      onSubmit={(event) => {
        event.preventDefault();
        setFilter({ ...filter, subject });
      }}
      className="panel dispatcher-dialog dispatcher-log"
    >
      <div className="dispatcher-dialog-head">
        <h2 id={titleId}>Dispatcher log</h2>
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </div>
      <div className="dispatcher-log-filter">
        <label>
          Level
          <select
            value={filter.level}
            onChange={(event) => {
              setFilter({ ...filter, level: event.target.value as LogLevel });
            }}
          >
            {LEVELS.map((level) => (
              <option key={level} value={level}>
                {level} and above
              </option>
            ))}
          </select>
        </label>
        <label>
          Ticket or question
          <Combobox
            aria-label="Ticket or question"
            value={subject}
            options={keys.options}
            hints={keys.hints}
            problem={keys.problem}
            marksNew={false}
            maxLength={100}
            placeholder="ARC-0001"
            onChange={setSubject}
          />
        </label>
        <Button type="submit">Filter</Button>
        <IconButton
          icon="refresh"
          label="Refresh"
          type="button"
          onClick={() => {
            // a reset loads the newest page only, not every older one shown
            void queryClient.resetQueries({ queryKey: logQuery(filter).queryKey });
          }}
        />
      </div>
      {log.isPending && <p className="muted">Loading the log...</p>}
      <FormError message={problemMessage(log.error, {}, 'The log could not be loaded.')} />
      {log.isSuccess && lines.length === 0 && <p className="muted">No lines.</p>}
      {lines.length > 0 && (
        <ol ref={linesRef} tabIndex={-1} className="dispatcher-log-lines" aria-label="Log lines">
          {lines.map((line) => (
            <li key={line.id} className={`log-${line.level}`}>
              <time dateTime={new Date(line.at).toISOString()}>{moment(line.at)}</time>
              <span className="log-level">{line.level}</span>
              {line.subject !== null && line.subject !== undefined && (
                <span className="log-subject">{line.subject}</span>
              )}
              <span className="log-message">{line.message}</span>
            </li>
          ))}
        </ol>
      )}
      {log.hasNextPage && (
        <Button
          type="button"
          disabled={log.isFetchingNextPage}
          onClick={() => {
            // the button goes with the last page; focus stays in the dialog
            void log.fetchNextPage().then((result) => {
              if (!result.hasNextPage) linesRef.current?.focus();
            });
          }}
        >
          {log.isFetchingNextPage ? 'Loading...' : 'Older lines'}
        </Button>
      )}
    </Modal>
  );
}
