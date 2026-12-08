import { useQuery } from '@tanstack/react-query';
import { useEffect, useRef, useState } from 'react';
import {
  PRIORITY_OPTIONS,
  STATUS_OPTIONS,
  isPriority,
  isStatus,
  splitList,
} from '../tickets/labels';
import { Button } from '../../shared/ui/Button';
import { Select } from '../../shared/ui/Select';
import { useToast } from '../../shared/ui/Toast';
import { boardsQuery } from '../boards/queries';
import { isAuto, withAuto } from '../tickets/autoLabel';
import {
  branchesQuery,
  useBoardChoices,
  useBranchChoices,
  useTicketLabelChoices,
  type CreatedBranch,
} from '../knownValues/queries';
import type { Ticket, TicketStatus } from '../tickets/queries';
import { AutoSwitch } from './AutoSwitch';
import { CreateBranchDialog } from './CreateBranchDialog';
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
  const toast = useToast();
  const boards = useQuery(boardsQuery());
  const repositoryBranches = useQuery(branchesQuery(ticket.projectId, ticket.boardId));
  // the dialog belongs to the ticket it was opened on
  const [creating, setCreating] = useState<{ key: string; name: string } | null>(null);
  // the save after a create runs on the version the ticket has by then
  const latest = useRef(actions);
  useEffect(() => {
    latest.current = actions;
  });
  const creatingName = creating?.key === ticket.key ? creating.name : null;
  const hasRepository =
    boards.data?.find((board) => board.id === ticket.boardId)?.repositoryId != null;

  function canCreateBranch(draft: string): boolean {
    const name = draft.trim();
    return (
      ticket.branch == null &&
      hasRepository &&
      name !== '' &&
      name !== (ticket.targetBranch ?? '') &&
      repositoryBranches.data !== undefined &&
      !repositoryBranches.data.includes(name)
    );
  }

  function created(branch: CreatedBranch) {
    setCreating(null);
    void latest.current.save({ targetBranch: branch.name });
    const made =
      branch.from == null
        ? `Branch ${branch.name} created.`
        : `Branch ${branch.name} created from ${branch.from}.`;
    toast({
      message: branch.created ? made : `Branch ${branch.name} exists already.`,
      tone: 'success',
    });
  }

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
          actions={actions}
          choices={assignees}
          change={(text) => ({ assignee: orNull(text) })}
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
          actions={actions}
          normalize={labelText}
          choices={labels}
          separator=","
          change={(text) => ({ labels: splitList(text) })}
        />
        <InlineField
          label="Target branch"
          value={ticket.targetBranch ?? ''}
          placeholder="Default branch"
          actions={actions}
          readOnly={Boolean(ticket.branch)}
          choices={branches}
          hint={ticket.branch ? 'Fixed once the ticket has started' : undefined}
          change={(text) => ({ targetBranch: orNull(text) })}
          paused={creatingName !== null}
          after={(draft) =>
            canCreateBranch(draft) && (
              <span
                className="branch-create"
                onMouseDown={(event) => {
                  // keeps the focus in the field; leaving it would save the unknown name
                  event.preventDefault();
                }}
              >
                <Button
                  className="small"
                  onClick={() => {
                    setCreating({ key: ticket.key, name: draft.trim() });
                  }}
                >
                  Create branch
                </Button>
              </span>
            )
          }
        />
        <TicketSpec ticket={ticket} actions={actions} />
        {ticket.status === 'blocked' && (
          <InlineField
            label="Blocked reason"
            value={ticket.blockedReason ?? ''}
            placeholder="Why it is blocked"
            actions={actions}
            wide
            change={(text) => ({ blockedReason: orNull(text) })}
          />
        )}
      </div>
      {creatingName !== null && (
        <CreateBranchDialog
          projectId={ticket.projectId}
          boardId={ticket.boardId}
          name={creatingName}
          onClose={() => {
            setCreating(null);
          }}
          onCreated={created}
        />
      )}
    </section>
  );
}
