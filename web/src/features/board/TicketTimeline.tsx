import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { Button } from '../../shared/ui/Button';
import { useNow } from '../../shared/lib/useNow';
import { MarkdownView } from '../markdown/lazy';
import type { Run } from '../runs/queries';
import type { Comment, HistoryLine } from '../tickets/queries';
import type { BranchCommits } from './commitQueries';
import { Composer } from './TicketComments';
import {
  KIND_LABELS,
  TIMELINE_KINDS,
  buildTimeline,
  byDay,
  commitsNote,
  countKinds,
  isLongText,
  type TimelineKind,
} from './timeline';
import { hiddenKindsSetting, orderSetting } from './timelineSettings';
import type { TicketActions } from './useTicketActions';

const TIME = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' });
const SEPARATOR = ` ${String.fromCharCode(0xb7)} `;
const FULL = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'medium' });

// A long text starts folded behind a button.
function Fold({
  text,
  className,
  children,
}: {
  text: string;
  className: string;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const long = isLongText(text);
  const folded = long && !open;
  return (
    <div className={className}>
      <div className="tl-fold" data-folded={folded}>
        {children}
      </div>
      {long && (
        <button
          type="button"
          className="tl-fold-button"
          aria-expanded={open}
          onClick={() => {
            setOpen(!open);
          }}
        >
          {open ? 'Show less' : 'Show more'}
        </button>
      )}
    </div>
  );
}

// History, comments, dispatcher notes, runs and commits of a ticket in one list, grouped by day.
export function TicketTimeline({
  history,
  comments,
  runs,
  commits,
  commitsFailed = false,
  actions,
  boardId,
}: {
  history: readonly HistoryLine[];
  comments: readonly Comment[];
  runs: readonly Run[];
  // Not loaded yet, or not asked for while another tab is shown.
  commits?: BranchCommits | undefined;
  commitsFailed?: boolean;
  actions: TicketActions;
  boardId?: string | undefined;
}) {
  const now = useNow(false);
  const order = orderSetting.use();
  const hidden = hiddenKindsSetting.use();
  const [composing, setComposing] = useState(false);
  const commentButton = useRef<HTMLButtonElement>(null);
  const wasComposing = useRef(false);
  const commitList = commits?.commits;
  const events = useMemo(
    () => buildTimeline(history, comments, runs, commitList),
    [history, comments, runs, commitList],
  );
  const note = commitsNote(commits, commitsFailed);
  const counts = useMemo(() => countKinds(events), [events]);
  const shown = events.filter((event) => !hidden.includes(event.kind));
  const ordered = order === 'newest' ? shown.toReversed() : shown;

  useEffect(() => {
    // hand focus back to the button that opened the box once it closes
    if (!composing && wasComposing.current) commentButton.current?.focus();
    wasComposing.current = composing;
  }, [composing]);

  function toggleKind(kind: TimelineKind) {
    hiddenKindsSetting.set(
      hidden.includes(kind) ? hidden.filter((each) => each !== kind) : [...hidden, kind],
    );
  }

  return (
    <div className="tl-timeline">
      <div className="tl-bar">
        <button
          ref={commentButton}
          type="button"
          className="btn small"
          disabled={composing}
          aria-expanded={composing}
          onClick={() => {
            setComposing(true);
          }}
        >
          Comment
        </button>
        <div className="tl-filters" role="group" aria-label="Filter kinds">
          {TIMELINE_KINDS.filter((kind) => counts.has(kind)).map((kind) => (
            <button
              key={kind}
              type="button"
              className={hidden.includes(kind) ? 'tl-chip' : 'tl-chip on'}
              aria-pressed={!hidden.includes(kind)}
              onClick={() => {
                toggleKind(kind);
              }}
            >
              {KIND_LABELS[kind]} ({String(counts.get(kind))})
            </button>
          ))}
        </div>
        <Button
          type="button"
          className="small"
          onClick={() => {
            orderSetting.set(order === 'newest' ? 'oldest' : 'newest');
          }}
        >
          Order: {order === 'newest' ? 'newest first' : 'oldest first'}
        </Button>
      </div>
      {note !== undefined && <p className="muted tl-note">{note}</p>}
      {composing && (
        <section aria-label="Comment composer">
          <Composer
            actions={actions}
            boardId={boardId}
            autoFocus
            onSent={() => {
              setComposing(false);
            }}
            onCancel={() => {
              setComposing(false);
            }}
          />
        </section>
      )}
      {ordered.length === 0 && (
        <p className="muted">{events.length === 0 ? 'No history yet.' : 'All kinds are hidden.'}</p>
      )}
      <div className="tl">
        {byDay(ordered, now).map((day, index) => (
          <section key={`${day.label}-${String(index)}`} aria-label={day.label} className="tl-day">
            <h4 className="tl-day-title">{day.label}</h4>
            <ol className="tl-list">
              {day.items.map((event) => {
                const { view } = event;
                return (
                  <li key={event.key} className="tl-item" data-kind={event.kind}>
                    <span className={`tl-dot tone-${view.tone}`} aria-hidden="true" />
                    <div className={view.highlight ? 'tl-body highlight' : 'tl-body'}>
                      <div className="tl-head">
                        <span className="tl-title">{view.title}</span>
                        <time
                          className="tl-time"
                          dateTime={new Date(event.at).toISOString()}
                          title={FULL.format(event.at)}
                        >
                          {TIME.format(event.at)}
                        </time>
                      </div>
                      {view.markdown !== undefined && (
                        <Fold text={view.markdown} className="tl-markdown">
                          <MarkdownView source={view.markdown} />
                        </Fold>
                      )}
                      <div className="tl-meta">
                        <span className="visually-hidden">
                          {KIND_LABELS[event.kind]}
                          {SEPARATOR}
                        </span>
                        {view.meta.join(SEPARATOR)}
                      </div>
                      {view.error && (
                        <Fold text={view.error} className="tl-error">
                          {view.error}
                        </Fold>
                      )}
                      {view.detail && (
                        <Fold text={view.detail} className="tl-detail">
                          {view.detail}
                        </Fold>
                      )}
                      {view.questionKey && (
                        <Link
                          className="tl-action"
                          to={`/questions?question=${encodeURIComponent(view.questionKey)}`}
                        >
                          Open {view.questionKey}
                        </Link>
                      )}
                    </div>
                  </li>
                );
              })}
            </ol>
          </section>
        ))}
      </div>
    </div>
  );
}
