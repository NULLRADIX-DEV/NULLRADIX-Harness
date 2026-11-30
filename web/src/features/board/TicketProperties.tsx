import {
  PRIORITIES,
  PRIORITY_LABELS,
  STATUSES,
  COLUMN_LABELS,
  isPriority,
  isStatus,
  splitList,
} from '../tickets/labels';
import { useBoardChoices, useBranchChoices, useTicketLabelChoices } from '../knownValues/queries';
import type { Ticket, TicketStatus } from '../tickets/queries';
import { InlineField } from './InlineField';
import { TicketSpec } from './TicketSpec';
import type { TicketActions } from './useTicketActions';

function labelText(text: string): string {
  return splitList(text).join(', ');
}

function orNull(text: string): string | null {
  const value = text.trim();
  return value === '' ? null : value;
}

export function TicketProperties({
  ticket,
  actions,
  onStatus,
}: {
  ticket: Ticket;
  actions: TicketActions;
  onStatus: (status: TicketStatus) => void;
}) {
  const { busy } = actions;
  const labels = useTicketLabelChoices(ticket.projectId, ticket.boardId);
  const assignees = useBoardChoices(ticket.projectId, ticket.boardId, 'assignees');
  const branches = useBranchChoices(ticket.projectId, ticket.boardId);
  return (
    <section className="db-properties-grid" aria-label="Properties">
      <div className="db-fields">
        <label className="field">
          <span>Status</span>
          <select
            value={ticket.status}
            aria-disabled={busy}
            onChange={(event) => {
              if (!busy && isStatus(event.target.value)) onStatus(event.target.value);
            }}
          >
            {STATUSES.map((status) => (
              <option key={status} value={status}>
                {COLUMN_LABELS[status]}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span>Priority</span>
          <select
            value={ticket.priority}
            aria-disabled={busy}
            onChange={(event) => {
              if (!busy && isPriority(event.target.value))
                void actions.save({ priority: event.target.value });
            }}
          >
            {PRIORITIES.map((priority) => (
              <option key={priority} value={priority}>
                {PRIORITY_LABELS[priority]}
              </option>
            ))}
          </select>
        </label>
        <label className="option-row db-field-check">
          <input
            type="checkbox"
            checked={ticket.needsPlanning}
            aria-disabled={busy}
            onChange={(event) => {
              if (busy) return;
              void actions.save({ needsPlanning: event.target.checked });
            }}
          />
          <span>Needs planning</span>
        </label>
        <InlineField
          label="Assignee"
          value={ticket.assignee ?? ''}
          placeholder="Nobody"
          busy={busy}
          choices={assignees}
          onConflict={actions.conflict}
          onSave={(text) => void actions.save({ assignee: orNull(text) })}
        />
        <InlineField
          label="Labels"
          value={ticket.labels.join(', ')}
          placeholder="comma separated"
          busy={busy}
          normalize={labelText}
          choices={labels}
          separator=","
          onConflict={actions.conflict}
          onSave={(text) => void actions.save({ labels: splitList(text) })}
        />
        <InlineField
          label="Target branch"
          value={ticket.targetBranch ?? ''}
          placeholder="Default branch"
          busy={busy}
          readOnly={Boolean(ticket.branch)}
          choices={branches}
          hint={ticket.branch ? 'Fixed once the ticket has started' : undefined}
          onConflict={actions.conflict}
          onSave={(text) => void actions.save({ targetBranch: orNull(text) })}
        />
        <TicketSpec ticket={ticket} actions={actions} />
        {ticket.status === 'blocked' && (
          <InlineField
            label="Blocked reason"
            value={ticket.blockedReason ?? ''}
            placeholder="Why it is blocked"
            busy={busy}
            wide
            onConflict={actions.conflict}
            onSave={(text) => void actions.save({ blockedReason: orNull(text) })}
          />
        )}
      </div>
    </section>
  );
}
