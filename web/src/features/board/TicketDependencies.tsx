import { useQuery } from '@tanstack/react-query';
import { CloseIcon } from '../../shared/ui/icons';
import { useState } from 'react';
import { DependencyGraphDialog } from '../dependencies/DependencyGraphDialog';
import { DependencyPicker } from '../dependencies/DependencyPicker';
import { canEditDependencies } from '../dependencies/picker';
import { dependencyGraphQuery, type GraphScopeOption } from '../dependencies/queries';
import { Button } from '../../shared/ui/Button';
import { COLUMN_LABELS } from '../tickets/labels';
import type { Ticket } from '../tickets/queries';
import type { TicketActions } from './useTicketActions';
import '../dependencies/dependencies.css';

function DependencyChip({
  depKey,
  title,
  open,
  onOpen,
}: {
  depKey: string;
  title: string | undefined;
  open?: ReadonlySet<string> | undefined;
  onOpen: (key: string) => void;
}) {
  const name = title ? `${depKey} ${title}` : depKey;
  const state = open && (open.has(depKey) ? ' - still open' : ' - finished');
  return (
    <button
      type="button"
      className={open?.has(depKey) ? 'dep is-open' : 'dep'}
      title={`${name}${state ?? ''}`}
      onClick={() => {
        onOpen(depKey);
      }}
    >
      {depKey}
    </button>
  );
}

function DependencyRow({
  label,
  keys,
  titles,
  open,
  onOpen,
}: {
  label: string;
  keys: readonly string[];
  titles: ReadonlyMap<string, string>;
  open?: ReadonlySet<string>;
  onOpen: (key: string) => void;
}) {
  if (keys.length === 0) return null;
  return (
    <div className="dep-row" role="group" aria-label={label}>
      <span className="dep-label">{label}</span>
      {keys.map((key) => (
        <DependencyChip
          key={key}
          depKey={key}
          title={titles.get(key)}
          open={open}
          onOpen={onOpen}
        />
      ))}
    </div>
  );
}

// Ticket, its spec and its board, as legacy offered them from the panel.
export function graphScopes(ticket: Ticket): readonly [GraphScopeOption, ...GraphScopeOption[]] {
  const spec: GraphScopeOption[] = ticket.spec
    ? [{ label: `Spec ${ticket.spec}`, scope: { kind: 'spec', spec: ticket.spec } }]
    : [];
  return [
    { label: 'Ticket', scope: { kind: 'ticket', key: ticket.key } },
    ...spec,
    { label: 'Board', scope: { kind: 'board', boardId: ticket.boardId } },
  ];
}

// What waits on open dependencies, as the move rules hold it back.
export function waitHint(ticket: Ticket): string | null {
  if (ticket.dependsOpen.length === 0) return null;
  if (ticket.status === 'in-progress') {
    return `Stays in ${COLUMN_LABELS['in-progress']}: Done waits until every dependency is finished.`;
  }
  if (ticket.status === 'blocked') {
    return `Stays in ${COLUMN_LABELS.blocked}: In progress and Done wait until every dependency is finished.`;
  }
  return null;
}

export function TicketDependencies({
  ticket,
  actions,
  onOpen,
}: {
  ticket: Ticket;
  actions: TicketActions;
  onOpen: (key: string) => void;
}) {
  const [graphOpen, setGraphOpen] = useState(false);
  const open = new Set(ticket.dependsOpen);
  const editable = canEditDependencies(ticket);
  const linked = ticket.dependsOn.length > 0 || ticket.dependents.length > 0;
  // the graph of the ticket names its neighbours without loading the whole board
  const graph = useQuery({
    ...dependencyGraphQuery(ticket.projectId, { kind: 'ticket', key: ticket.key }, true),
    enabled: linked,
  });
  const titles = new Map((graph.data?.nodes ?? []).map((each) => [each.key, each.title]));
  const none = !linked && ticket.unlocks.length === 0;
  const hint = waitHint(ticket);
  return (
    <section className="db-side-section" aria-label="Dependencies">
      <h3 className="db-side-title">Dependencies</h3>
      {none && !editable && <p className="muted">None.</p>}
      <div className="db-deps">
        {(ticket.dependsOn.length > 0 || editable) && (
          <div className="dep-row" role="group" aria-label="Depends on">
            <span className="dep-label">Depends on</span>
            {ticket.dependsOn.length === 0 && <span className="muted">nothing</span>}
            {ticket.dependsOn.map((key) => (
              <span key={key} className="dep-item">
                <DependencyChip depKey={key} title={titles.get(key)} open={open} onOpen={onOpen} />
                {editable && (
                  <button
                    type="button"
                    className="dep-remove"
                    aria-label={`Remove ${key}`}
                    title={`Remove ${key}`}
                    disabled={actions.busy}
                    onClick={() => {
                      void actions.save({ dependsOnRemove: [key] });
                    }}
                  >
                    <CloseIcon />
                  </button>
                )}
              </span>
            ))}
          </div>
        )}
        {editable && (
          <DependencyPicker
            target={ticket}
            busy={actions.busy}
            onAdd={(key) => actions.save({ dependsOnAdd: [key] })}
          />
        )}
        <DependencyRow label="Needed by" keys={ticket.dependents} titles={titles} onOpen={onOpen} />
        <DependencyRow
          label="Ready once this is done"
          keys={ticket.unlocks}
          titles={titles}
          onOpen={onOpen}
        />
        {hint && <p className="muted">{hint}</p>}
        {linked && (
          <Button
            className="small dep-graph-open"
            onClick={() => {
              setGraphOpen(true);
            }}
          >
            Show graph
          </Button>
        )}
      </div>
      {graphOpen && (
        <DependencyGraphDialog
          projectId={ticket.projectId}
          scopes={graphScopes(ticket)}
          onClose={() => {
            setGraphOpen(false);
          }}
          onOpenTicket={(key) => {
            setGraphOpen(false);
            if (key !== ticket.key) onOpen(key);
          }}
        />
      )}
    </section>
  );
}
