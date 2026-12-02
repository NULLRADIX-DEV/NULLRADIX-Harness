import { useId, type DragEvent, type KeyboardEvent, type MouseEvent } from 'react';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { Card as CardFrame } from '../../shared/ui/Card';
import { Progress } from '../../shared/ui/Progress';
import type { HostAttributes } from '../../shared/ui/SlotHost';
import type { ActiveWork } from '../runs/activeWork';
import { RunningRow } from '../runs/RunningRow';
import { waitsForReview } from '../review/reason';
import { PRIORITY_LABELS } from '../tickets/labels';
import type { Column, Priority, TicketCard as Card } from '../tickets/queries';
import { stepTarget } from './dragRules';
import { dragStore } from './dragStore';
import { CheckIcon } from '../../shared/ui/icons';
import { selection, useIsSelected } from './selectionStore';

function StepsProgress({ done, total }: { done: number; total: number }) {
  return (
    <Progress done={done} total={total} label="Steps done" caption="steps done">
      <span className="card-steps">
        <span
          className="card-steps-bar"
          role="progressbar"
          aria-label="Steps done"
          aria-valuemin={0}
          aria-valuemax={total}
          aria-valuenow={done}
        >
          <span
            className={done >= total ? 'card-steps-fill complete' : 'card-steps-fill'}
            style={{ width: `${String(Math.round((done / total) * 100))}%` }}
          />
        </span>
        <span className="card-steps-text">
          {done}/{total} steps
        </span>
      </span>
    </Progress>
  );
}

const PRIORITY_TONE: Record<Priority, BadgeTone> = {
  urgent: 'danger',
  high: 'blocked',
  normal: 'neutral',
  low: 'neutral',
};

function leadingStatus(ticket: Card) {
  if (ticket.status === 'done' || ticket.status === 'not-needed') return null;
  if (waitsForReview(ticket.status, ticket.blockedReason)) {
    return { kind: 'review', label: 'Review needed', tone: 'blocked' as const };
  }
  if (ticket.status === 'blocked') {
    return {
      kind: 'blocked',
      label: 'Blocked',
      tone: 'blocked' as const,
      detail: ticket.blockedReason?.trim(),
    };
  }
  if (ticket.waiting) {
    return {
      kind: 'waiting',
      tone: 'waiting' as const,
      label: ticket.dependsOpen.length
        ? `waits on ${ticket.dependsOpen.join(', ')}`
        : 'Waiting on dependencies',
    };
  }
  if (ticket.openQuestions.length > 0) {
    return {
      kind: 'question',
      label: 'Question open',
      tone: 'waiting' as const,
      detail: ticket.openQuestions.join(', '),
    };
  }
  if (ticket.needsPlanning && ticket.status !== 'in-planning') {
    return { kind: 'planning', label: 'Needs planning', tone: 'waiting' as const };
  }
  return null;
}

const ATTACHMENTS = [
  { field: 'plan', label: 'Plan' },
  { field: 'handbook', label: 'Handbook' },
  { field: 'diagram', label: 'Diagram' },
] as const;

// The card element takes the list item role, position and ref of the column it sits in.
export function TicketCard({
  ticket,
  onOpen,
  work,
  fresh = false,
  onMove,
  onPick,
  groupOf,
  ...host
}: {
  ticket: Card;
  onOpen: (key: string) => void;
  onMove?: ((card: Card, target: Column) => void) | undefined;
  onPick?: ((card: Card, mode: 'toggle' | 'range') => void) | undefined;
  groupOf?: ((card: Card) => readonly Card[]) | undefined;
  work?: ActiveWork | undefined;
  fresh?: boolean;
} & Omit<HostAttributes, 'as'>) {
  const id = useId();
  const selected = useIsSelected(ticket.key);
  const status = leadingStatus(ticket);
  const attachments = ATTACHMENTS.filter(({ field }) => ticket.texts.includes(field));
  const hasFooter =
    ticket.priority !== 'normal' ||
    Boolean(ticket.assignee) ||
    ticket.labels.length > 0 ||
    attachments.length > 0 ||
    ticket.stepsTotal > 0;
  const description = [
    ...(work ? [`${id}-running`] : []),
    ...(status ? [`${id}-status`] : []),
    ...(hasFooter ? [`${id}-footer`] : []),
    ...(selected ? [`${id}-selected`] : []),
  ].join(' ');
  function onDragStart(event: DragEvent<HTMLElement>) {
    const node = event.currentTarget;
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', ticket.key);
    dragStore.start(ticket, groupOf?.(ticket));
    // after the browser took the drag image, so the ghost keeps the flat look
    setTimeout(() => {
      node.dataset['dragging'] = 'true';
    }, 0);
  }
  function onDragEnd(event: DragEvent<HTMLElement>) {
    delete event.currentTarget.dataset['dragging'];
    dragStore.end();
  }
  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (!event.shiftKey || event.ctrlKey || event.metaKey || event.altKey || !onMove) return;
    if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return;
    event.preventDefault();
    const target = stepTarget(ticket, event.key === 'ArrowRight' ? 1 : -1);
    if (target !== null) onMove(ticket, target);
  }
  function onOpenClick(event: MouseEvent<HTMLButtonElement>) {
    const mode = event.ctrlKey || event.metaKey ? 'toggle' : event.shiftKey ? 'range' : null;
    if (mode !== null && onPick) {
      onPick(ticket, mode);
      return;
    }
    selection.clear();
    onOpen(ticket.key);
  }
  return (
    <CardFrame
      {...host}
      as="article"
      data-selected={selected ? 'true' : undefined}
      aria-roledescription="draggable card"
      draggable={onMove !== undefined}
      onDragStart={onMove ? onDragStart : undefined}
      onDragEnd={onMove ? onDragEnd : undefined}
      onKeyDown={onMove ? onKeyDown : undefined}
      className={[
        'card db-card',
        ticket.waiting && 'is-waiting',
        work && 'is-running',
        selected && 'is-selected',
        fresh && 'is-fresh',
      ]
        .filter(Boolean)
        .join(' ')}
    >
      <button
        type="button"
        className="db-card-open"
        aria-labelledby={`${id}-key ${id}-title`}
        aria-describedby={description || undefined}
        onMouseDown={(event) => {
          // a range click would select text
          if (event.shiftKey) event.preventDefault();
        }}
        onClick={onOpenClick}
      >
        <span className="card-top card-heading">
          <span className="card-id" id={`${id}-key`}>
            {ticket.key}
          </span>
          <span className="card-title" id={`${id}-title`}>
            {ticket.title}
          </span>
          {status && (
            <span
              id={`${id}-status`}
              className={
                status.kind === 'waiting'
                  ? 'card-status card-waiting'
                  : `card-status card-status-${status.kind}`
              }
            >
              <Badge as="strong" tone={status.tone}>
                {status.label}
              </Badge>
              {status.detail && (
                <span className="card-status-detail" title={status.detail}>
                  {status.detail}
                </span>
              )}
            </span>
          )}
        </span>
        {work && <RunningRow work={work} id={`${id}-running`} />}
        {hasFooter && (
          <span className="card-footer" id={`${id}-footer`}>
            <span className="chips card-labels">
              {ticket.priority !== 'normal' && (
                <Badge tone={PRIORITY_TONE[ticket.priority]} className={`prio-${ticket.priority}`}>
                  {PRIORITY_LABELS[ticket.priority]}
                </Badge>
              )}
              {ticket.assignee && <Badge>@{ticket.assignee}</Badge>}
              {attachments.map(({ field, label }) => (
                <Badge key={field}>{label}</Badge>
              ))}
              {ticket.labels.map((label) => (
                <span key={label} className="tag">
                  {label}
                </span>
              ))}
            </span>
            {ticket.stepsTotal > 0 && (
              <StepsProgress done={ticket.stepsDone} total={ticket.stepsTotal} />
            )}
          </span>
        )}
      </button>
      {selected && (
        <span className="db-card-check" id={`${id}-selected`}>
          <CheckIcon />
          <span className="visually-hidden">Selected</span>
        </span>
      )}
    </CardFrame>
  );
}
