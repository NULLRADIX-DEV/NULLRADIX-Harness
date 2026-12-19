import { useQueryClient } from '@tanstack/react-query';
import { defaultRangeExtractor, useVirtualizer, type Range } from '@tanstack/react-virtual';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type RefObject,
} from 'react';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Button } from '../../../shared/ui/Button';
import { FormError } from '../../../shared/ui/FormError';
import { Segmented } from '../../../shared/ui/Segmented';
import { useRunEvents } from '../queries';
import { teamMessageKeys, useRunTeamMessages } from '../teamQueries';
import { TimelineBuilder, teamNotes, withTeam } from './build';
import { FILTERS, MAIN_AGENT, filterOf, type FilterKind, type TimelineItem } from './model';
import { TimelineRow } from './TimelineRow';
import './timeline.css';

// A timeline of more steps than this draws only the steps in view; a shorter one is plain.
export const WINDOW_FROM = 150;
// Used until a step is measured.
export const STEP_ESTIMATE = 48;
const OVERSCAN = 8;
// Within this many pixels of the end the view counts as following the newest step.
const FOLLOW_SLACK = 24;

interface ListProps {
  items: readonly TimelineItem[];
  open: ReadonlySet<string>;
  onToggle: (key: string) => void;
  following: RefObject<boolean>;
  active: boolean;
}

function rowClass(item: TimelineItem): string {
  return `rt-row rt-row-${item.kind}`;
}

function TimelineList({ items, open, onToggle, following, active }: ListProps) {
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const windowed = items.length > WINDOW_FROM;
  const getItemKey = useCallback((index: number) => items[index]?.key ?? index, [items]);
  // the step that holds focus stays drawn, however far the reader scrolls from it
  const [focusedKey, setFocusedKey] = useState<string | null>(null);
  const focusedIndex = useMemo(
    () => (focusedKey === null ? -1 : items.findIndex((item) => item.key === focusedKey)),
    [items, focusedKey],
  );
  const pendingFocus = useRef<string | null>(null);
  const rangeExtractor = useCallback(
    (range: Range) => {
      const drawn = defaultRangeExtractor(range);
      if (focusedIndex < 0 || drawn.includes(focusedIndex)) return drawn;
      return [...drawn, focusedIndex].sort((left, right) => left - right);
    },
    [focusedIndex],
  );
  // eslint-disable-next-line react-hooks/incompatible-library -- no React Compiler in this build
  const virtualizer = useVirtualizer({
    count: windowed ? items.length : 0,
    getScrollElement: () => scroller,
    estimateSize: () => STEP_ESTIMATE,
    overscan: OVERSCAN,
    getItemKey,
    rangeExtractor,
  });

  // a run that goes on is followed to its newest step, unless the reader scrolled away
  useLayoutEffect(() => {
    if (!active || !scroller || !following.current || items.length === 0) return;
    if (windowed) virtualizer.scrollToIndex(items.length - 1, { align: 'end' });
    else scroller.scrollTop = scroller.scrollHeight;
  }, [active, scroller, following, items.length, windowed, virtualizer]);

  function onScroll() {
    if (!scroller) return;
    const away = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    following.current = away < FOLLOW_SLACK;
  }

  // Focuses the step asked for once its row is drawn; drops the ask when the step is gone.
  function focusPending() {
    const key = pendingFocus.current;
    if (key === null) return;
    const index = items.findIndex((item) => item.key === key);
    const row = scroller?.querySelector<HTMLElement>(`[data-index="${String(index)}"]`);
    if (index >= 0 && !row) return;
    pendingFocus.current = null;
    (row?.querySelector<HTMLElement>('.rt-head') ?? row)?.focus({ preventScroll: true });
  }

  // the drawn row may come one render after the scroll, so a render ends in the focus
  useLayoutEffect(() => {
    focusPending();
  });

  function focusRow(index: number) {
    if (!windowed) {
      const row = scroller?.querySelector<HTMLElement>(`[data-index="${String(index)}"]`);
      (row?.querySelector<HTMLElement>('.rt-head') ?? row)?.focus();
      return;
    }
    const key = items[index]?.key;
    if (key === undefined) return;
    setFocusedKey(key);
    pendingFocus.current = key;
    virtualizer.scrollToIndex(index);
    focusPending();
  }

  function onFocus(event: FocusEvent<HTMLDivElement>) {
    const row = (event.target as HTMLElement).closest<HTMLElement>('[data-index]');
    const key = items[Number(row?.dataset['index'])]?.key;
    if (key !== undefined) setFocusedKey(key);
  }

  function onBlur(event: FocusEvent<HTMLDivElement>) {
    if (!event.currentTarget.contains(event.relatedTarget)) setFocusedKey(null);
  }

  // Arrows move between steps, as a window may not hold the next one for Tab to find.
  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const row = (event.target as HTMLElement).closest<HTMLElement>('[data-index]');
    if (!row || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
    const at = Number(row.dataset['index']);
    const last = items.length - 1;
    const next = {
      ArrowDown: Math.min(last, at + 1),
      ArrowUp: Math.max(0, at - 1),
      Home: 0,
      End: last,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    focusRow(next);
  }

  return (
    <div
      ref={setScroller}
      className="rt-scroll"
      role="region"
      aria-label="Timeline"
      tabIndex={0}
      onScroll={onScroll}
      onKeyDown={onKeyDown}
      onFocus={onFocus}
      onBlur={onBlur}
    >
      {windowed ? (
        <ol
          className="rt-list"
          style={{ position: 'relative', height: virtualizer.getTotalSize() }}
        >
          {virtualizer.getVirtualItems().map((slot) => {
            const item = items[slot.index];
            if (item === undefined) return null;
            return (
              <li
                key={slot.key}
                ref={virtualizer.measureElement}
                data-index={slot.index}
                tabIndex={-1}
                aria-posinset={slot.index + 1}
                aria-setsize={items.length}
                className={rowClass(item)}
                style={{
                  position: 'absolute',
                  top: 0,
                  left: 0,
                  width: '100%',
                  transform: `translateY(${String(slot.start)}px)`,
                }}
              >
                <TimelineRow item={item} open={open.has(item.key)} onToggle={onToggle} />
              </li>
            );
          })}
        </ol>
      ) : (
        <ol className="rt-list">
          {items.map((item, index) => (
            <li key={item.key} data-index={index} tabIndex={-1} className={rowClass(item)}>
              <TimelineRow item={item} open={open.has(item.key)} onToggle={onToggle} />
            </li>
          ))}
        </ol>
      )}
    </div>
  );
}

function plural(count: number, noun: string): string {
  return `${String(count)} ${noun}${count === 1 ? '' : 's'}`;
}

// A run as a timeline: what the agent said, called, changed and failed at, filtered by kind.
export function RunTimeline({
  runId,
  active,
  inTeam = false,
  onFinished,
}: {
  runId: string;
  active: boolean;
  // The run is a member of a team, so its channel messages are read.
  inTeam?: boolean;
  // Called once the log has ended, which may be before the list of runs says so.
  onFinished?: () => void;
}) {
  const log = useRunEvents(runId);
  const client = useQueryClient();
  useEffect(() => {
    if (!log.finished) return;
    onFinished?.();
    // the span of the run is closed now, so the messages are read again
    void client.invalidateQueries({ queryKey: teamMessageKeys.run(runId) });
  }, [log.finished, onFinished, client, runId]);
  // the timeline goes on from the lines already read; the count says how many there are
  const [incremental] = useState(() => new TimelineBuilder());
  const built = useMemo(
    () => incremental.update(log.lines, log.count, log.finished),
    [incremental, log.lines, log.count, log.finished],
  );
  const team = useRunTeamMessages(runId, inTeam);
  const notes = useMemo(() => teamNotes(team.data ?? [], runId), [team.data, runId]);
  const timeline = useMemo(() => withTeam(built, notes), [built, notes]);
  const [hidden, setHidden] = useState<ReadonlySet<FilterKind>>(new Set());
  const [chosen, setChosen] = useState(MAIN_AGENT);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const following = useRef(active);

  const agent = timeline.agents.some((member) => member.id === chosen) ? chosen : MAIN_AGENT;
  const own = useMemo(
    () => timeline.items.filter((item) => item.agent === agent),
    [timeline, agent],
  );
  const counts = useMemo(() => {
    const found: Record<FilterKind, number> = { text: 0, tools: 0, edits: 0, errors: 0 };
    for (const item of own) found[filterOf(item)] += 1;
    return found;
  }, [own]);
  const shown = useMemo(() => own.filter((item) => !hidden.has(filterOf(item))), [own, hidden]);

  const toggle = useCallback((key: string) => {
    setOpen((current) => {
      const next = new Set(current);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  }, []);

  function toggleFilter(kind: FilterKind) {
    setHidden((current) => {
      const next = new Set(current);
      if (!next.delete(kind)) next.add(kind);
      return next;
    });
  }

  return (
    <section className="run-transcript run-timeline" aria-label="Transcript">
      <div className="run-section-head">
        <h4>Transcript</h4>
        <span className="rt-actions">
          <Button
            type="button"
            className="small"
            onClick={() => {
              setOpen(new Set(shown.map((item) => item.key)));
            }}
          >
            Expand all
          </Button>
          <Button
            type="button"
            className="small"
            onClick={() => {
              setOpen(new Set());
            }}
          >
            Collapse all
          </Button>
        </span>
      </div>
      {timeline.agents.length > 1 && (
        <Segmented
          label="Agent"
          value={agent}
          options={timeline.agents.map((member) => ({ value: member.id, label: member.label }))}
          onChange={setChosen}
        />
      )}
      <div className="rt-filters" role="group" aria-label="Show">
        {FILTERS.map(({ kind, label }) => (
          <button
            key={kind}
            type="button"
            className="rt-filter"
            aria-pressed={!hidden.has(kind)}
            onClick={() => {
              toggleFilter(kind);
            }}
          >
            {label}
            <span className="muted">{` ${String(counts[kind])}`}</span>
          </button>
        ))}
        <span className="muted rt-total">{plural(shown.length, 'step')}</span>
      </div>
      {shown.length > 0 && (
        <TimelineList
          items={shown}
          open={open}
          onToggle={toggle}
          following={following}
          active={active && !log.finished}
        />
      )}
      {shown.length === 0 && !log.refused && !log.loaded && !log.retrying && (
        <p className="muted">Loading the transcript...</p>
      )}
      {shown.length === 0 && !log.refused && log.loaded && (
        <p className="muted">
          {own.length > 0
            ? 'No step matches the filters.'
            : log.finished
              ? 'Nothing was logged.'
              : 'No lines yet.'}
        </p>
      )}
      {team.isError && (
        <p className="form-error" role="status">
          Could not load the team messages.
        </p>
      )}
      <FormError message={problemMessage(log.refused, {}, 'Could not load the transcript.')} />
      {log.retrying && <p className="form-error">Cannot reach the transcript, retrying.</p>}
    </section>
  );
}
