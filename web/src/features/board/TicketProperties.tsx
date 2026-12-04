import {
  PRIORITY_OPTIONS,
  STATUS_OPTIONS,
  isPriority,
  isStatus,
  splitList,
} from '../tickets/labels';
import { Select } from '../../shared/ui/Select';
import { isAuto, withAuto } from '../tickets/autoLabel';
import { useBoardChoices, useBranchChoices, useTicketLabelChoices } from '../knownValues/queries';
import type { Ticket, TicketStatus } from '../tickets/queries';
import { AutoSwitch } from './AutoSwitch';
import { InlineField } from './InlineField';
import { TicketSpec } from './TicketSpec';
import { useAutoLabelsState } from './useAutoLabels';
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
  const { opt, failed } = useAutoLabelsState();
  return (
    <section className="db-properties-grid" aria-label="Properties">
      <div className="db-fields">
        <label className="field">
          <span>Status</span>
          <Select
            value={ticket.status}
            options={STATUS_OPTIONS}
            locked={busy}
            onChange={(status) => {
              if (!busy && isStatus(status)) onStatus(status);
            }}
          />
        </label>
        <label className="field">
          <span>Priority</span>
          <Select
            value={ticket.priority}
            options={PRIORITY_OPTIONS}
            locked={busy}
            onChange={(priority) => {
              if (!busy && isPriority(priority)) void actions.setPriority(priority);
            }}
          />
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
        <AutoSwitch
          on={opt !== null && isAuto(ticket.labels, opt)}
          opt={opt}
          failed={failed}
          busy={busy}
          onChange={(on) => {
            if (opt !== null) void actions.save({ labels: withAuto(ticket.labels, on, opt) });
          }}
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
