import { useQuery } from '@tanstack/react-query';
import {
  useEffect,
  useId,
  useRef,
  useState,
  type DragEvent,
  type KeyboardEvent,
  type MouseEvent,
} from 'react';
import { Badge } from '../../shared/ui/Badge';
import { Card as CardFrame } from '../../shared/ui/Card';
import { Progress } from '../../shared/ui/Progress';
import type { HostAttributes } from '../../shared/ui/SlotHost';
import { accountsQuery } from '../accounts/queries';
import { workLabel, type ActiveWork } from '../runs/activeWork';
import { RunningRow } from '../runs/RunningRow';
import { waitsForReview } from '../review/reason';
import { isAuto, type AutoLabels } from '../tickets/autoLabel';
import { PRIORITY_LABELS, PRIORITY_TONE } from '../tickets/labels';
import type { TicketCard as Card } from '../tickets/queries';
import { holdOf, holdingRun } from './hold';
import { dragStore } from './dragStore';
import { AutoIcon, CheckIcon } from '../../shared/ui/icons';
import { TeamChip } from '../teams/TeamChip';
import type { TeamCard } from '../teams/queries';
import { EstimateChip } from '../estimates/EstimateChip';
import { EstimateDialog } from '../estimates/EstimateDialog';
import { chipOf } from '../estimates/format';
import { useDensity } from './density';
import { ClaudeMark } from './ClaudeMark';
import { cardEdit, useIsEditing, useIsEditingLabels } from './editStore';
import { LabelEdit } from './LabelEdit';
import { PriorityMenu } from './PriorityMenu';
import { initials } from './TicketComments';
import { TitleEdit } from './TitleEdit';
import type { CardEdit } from './useCardEdit';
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

const AUTO_TITLE = 'Runs on its own';

// The compact card's agent badge: the Claude mark, pulsing with the account while work is active.
function CompactAgent({
  id,
  work,
  auto,
}: {
  id: string;
  work: ActiveWork | undefined;
  auto: boolean;
}) {
  const accountId = work?.accountId ?? null;
  const { data: account } = useQuery({
    ...accountsQuery(),
    enabled: accountId !== null,
    select: (list) => list.items.find((each) => each.id === accountId)?.name,
  });
  return (
    <span className="card-agent" title={work ? workLabel(work) : AUTO_TITLE}>
      {account !== undefined && (
        <span className="card-agent-account" title={`Account: ${account}`} aria-hidden="true">
          {initials(account)}
        </span>
      )}
      <span className={work ? 'card-agent-logo active' : 'card-agent-logo'}>
        <ClaudeMark />
      </span>
      {work && (
        <span className="visually-hidden" id={`${id}-running`}>
          {account === undefined ? workLabel(work) : `${workLabel(work)}, account ${account}`}
        </span>
      )}
      {auto && (
        <span className="visually-hidden" id={`${id}-auto`}>
          {AUTO_TITLE}
        </span>
      )}
    </span>
  );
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
  onStep,
  onPick,
  groupOf,
  edit,
  autoLabels,
  team,
  ...host
}: {
  ticket: Card;
  onOpen: (key: string) => void;
  onStep?: ((card: Card, direction: 1 | -1) => void) | undefined;
  onPick?: ((card: Card, mode: 'toggle' | 'range') => void) | undefined;
  groupOf?: ((card: Card) => readonly Card[]) | undefined;
  edit?: CardEdit | undefined;
  // the labels of the dispatcher, once known; the card marks an Auto ticket with them
  autoLabels?: AutoLabels | null | undefined;
  work?: ActiveWork | undefined;
  // the newest team of the ticket, if it has one
  team?: TeamCard | undefined;
  fresh?: boolean;
} & Omit<HostAttributes, 'as'>) {
  const id = useId();
  const selected = useIsSelected(ticket.key);
  const editing = useIsEditing(ticket.key) && edit !== undefined;
  const compact = useDensity() === 'compact';
  const openRef = useRef<HTMLButtonElement>(null);
  const refocus = useRef(false);
  const status = leadingStatus(ticket);
  const auto = autoLabels != null && isAuto(ticket.labels, autoLabels);
  // A run under way holds the ticket, so the board does not move it; a session does not.
  const held = holdOf(work);
  const drag = held === undefined && onStep !== undefined;
  const [labelsOpen, setLabelsOpen] = useState(false);
  const [estimateOpen, setEstimateOpen] = useState(false);
  const hasEstimate = chipOf(ticket.estimate, ticket.status) !== null;
  const editingLabels = useIsEditingLabels(ticket.key);
  // the compact card keeps to the title, the priority and its labels
  const attachments = compact
    ? []
    : ATTACHMENTS.filter(({ field }) => ticket.texts.includes(field));
  const assignee = compact ? undefined : ticket.assignee;
  const steps = !compact && ticket.stepsTotal > 0;
  const hasLabels = ticket.labels.length > 0;
  const foldLabels = compact && hasLabels && !labelsOpen && !editingLabels;
  const hasFooter =
    ticket.priority !== 'normal' ||
    hasEstimate ||
    Boolean(assignee) ||
    hasLabels ||
    attachments.length > 0 ||
    steps;
  const description = [
    ...(work ? [`${id}-running`] : []),
    ...(held ? [`${id}-held`] : []),
    ...(auto ? [`${id}-auto`] : []),
    ...(status ? [`${id}-status`] : []),
    ...(team && team.state !== 'stopped' ? [`${id}-team`] : []),
    ...(hasFooter ? [`${id}-footer`] : []),
    ...(selected ? [`${id}-selected`] : []),
  ].join(' ');
  useEffect(
    () => () => {
      cardEdit.stop(ticket.key);
    },
    [ticket.key],
  );
  useEffect(() => {
    if (editing || !refocus.current) return;
    refocus.current = false;
    openRef.current?.focus();
  }, [editing]);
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
    const plain = !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey;
    if (plain && event.key === 'F2' && edit) {
      event.preventDefault();
      cardEdit.start(ticket.key);
      return;
    }
    if (!event.shiftKey || event.ctrlKey || event.metaKey || event.altKey || !onStep) return;
    if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return;
    event.preventDefault();
    onStep(ticket, event.key === 'ArrowRight' ? 1 : -1);
  }
  function onOpenClick(event: MouseEvent<HTMLElement>) {
    const mode = event.ctrlKey || event.metaKey ? 'toggle' : event.shiftKey ? 'range' : null;
    if (mode !== null && onPick) {
      onPick(ticket, mode);
      return;
    }
    selection.clear();
    onOpen(ticket.key);
  }
  function onShiftDown(event: MouseEvent<HTMLElement>) {
    // a range click would select text
    if (event.shiftKey) event.preventDefault();
  }
  const heading = (
    <span className="card-top card-heading">
      <span className="card-key-row">
        <span className="card-id" id={`${id}-key`}>
          {ticket.key}
        </span>
        {compact && (auto || work) && <CompactAgent id={id} work={work} auto={auto} />}
        {!compact && auto && (
          <span className="card-auto" title={AUTO_TITLE}>
            <AutoIcon />
            <span className="visually-hidden" id={`${id}-auto`}>
              {AUTO_TITLE}
            </span>
          </span>
        )}
      </span>
      {editing ? (
        <TitleEdit
          id={`${id}-title`}
          cardKey={ticket.key}
          title={ticket.title}
          onSave={(title) => edit.rename(ticket, title)}
          onDone={(back) => {
            refocus.current = back;
            cardEdit.stop(ticket.key);
          }}
        />
      ) : (
        <span className="card-title" id={`${id}-title`} title={compact ? ticket.title : undefined}>
          {ticket.title}
        </span>
      )}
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
      {team && <TeamChip card={team} id={`${id}-team`} />}
    </span>
  );
  const running = work && (
    <>
      {!compact && (
        <RunningRow
          work={work}
          id={`${id}-running`}
          title={held ? holdingRun(held, ticket.key) : undefined}
        />
      )}
      {held && (
        <span className="visually-hidden" id={`${id}-held`}>
          {holdingRun(held, ticket.key)}
        </span>
      )}
    </>
  );
  return (
    <CardFrame
      {...host}
      as="article"
      data-selected={selected ? 'true' : undefined}
      aria-roledescription={held ? 'card' : 'draggable card'}
      draggable={drag && !editing}
      onDragStart={drag ? onDragStart : undefined}
      onDragEnd={drag ? onDragEnd : undefined}
      onKeyDown={onStep || edit ? onKeyDown : undefined}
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
      {editing ? (
        <div className="db-card-open">
          {heading}
          {running}
        </div>
      ) : (
        <button
          ref={openRef}
          type="button"
          className="db-card-open"
          aria-labelledby={`${id}-key ${id}-title`}
          aria-describedby={description || undefined}
          onMouseDown={onShiftDown}
          onClick={onOpenClick}
        >
          {heading}
          {running}
        </button>
      )}
      {hasFooter && (
        <div
          className="card-footer"
          id={`${id}-footer`}
          // the button above is the keyboard way in; a click here opens like it
          onMouseDown={onShiftDown}
          onClick={onOpenClick}
        >
          <span className="chips card-labels" id={`${id}-labels`}>
            {ticket.priority !== 'normal' &&
              (edit ? (
                <PriorityMenu
                  priority={ticket.priority}
                  tone={PRIORITY_TONE[ticket.priority]}
                  cardKey={ticket.key}
                  onPick={(priority) => void edit.setPriority(ticket, priority)}
                />
              ) : (
                <Badge tone={PRIORITY_TONE[ticket.priority]} className={`prio-${ticket.priority}`}>
                  {PRIORITY_LABELS[ticket.priority]}
                </Badge>
              ))}
            <EstimateChip
              estimate={ticket.estimate}
              status={ticket.status}
              onOpen={() => {
                setEstimateOpen(true);
              }}
            />
            {assignee && <Badge>@{assignee}</Badge>}
            {attachments.map(({ field, label }) => (
              <Badge key={field}>{label}</Badge>
            ))}
            {compact && hasLabels && !editingLabels && (
              <button
                type="button"
                className="card-labels-toggle"
                aria-expanded={labelsOpen}
                aria-controls={`${id}-labels`}
                onClick={(event) => {
                  event.stopPropagation();
                  setLabelsOpen((open) => !open);
                }}
              >
                {`Labels (${String(ticket.labels.length)})`}
              </button>
            )}
            {foldLabels && (
              <span className="visually-hidden">{`Labels: ${ticket.labels.join(', ')}`}</span>
            )}
            {!foldLabels &&
              (edit ? (
                <LabelEdit ticket={ticket} edit={edit} floating={false} />
              ) : (
                ticket.labels.map((label) => (
                  <span key={label} className="tag">
                    {label}
                  </span>
                ))
              ))}
          </span>
          {steps && <StepsProgress done={ticket.stepsDone} total={ticket.stepsTotal} />}
        </div>
      )}
      {!hasFooter && edit && <LabelEdit ticket={ticket} edit={edit} floating />}
      {estimateOpen && (
        // a portal still bubbles to the card: its clicks and keys are not the card's
        <span
          onClick={(event) => {
            event.stopPropagation();
          }}
          onKeyDown={(event) => {
            event.stopPropagation();
          }}
        >
          <EstimateDialog
            ticketKey={ticket.key}
            status={ticket.status}
            onClose={() => {
              setEstimateOpen(false);
            }}
          />
        </span>
      )}
      {selected && (
        <span className="db-card-check" id={`${id}-selected`}>
          <CheckIcon />
          <span className="visually-hidden">Selected</span>
        </span>
      )}
    </CardFrame>
  );
}
