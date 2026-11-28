import { splitList } from '../tickets/labels';
import type { Ticket } from '../tickets/queries';
import { InlineField } from './InlineField';
import type { TicketActions } from './useTicketActions';

function orNull(text: string): string | null {
  const value = text.trim();
  return value === '' ? null : value;
}

function listText(separator: string) {
  return (text: string) => splitList(text, separator).join(`${separator} `);
}

const PATHS = listText(',');
const INTERFACES = listText(';');

// The spec a ticket comes from and the areas it touches, uses and delivers.
export function TicketSpec({ ticket, actions }: { ticket: Ticket; actions: TicketActions }) {
  const { busy } = actions;
  return (
    <>
      <InlineField
        label="Spec"
        value={ticket.spec ?? ''}
        placeholder="e.g. 001-login"
        busy={busy}
        onConflict={actions.conflict}
        onSave={(text) => void actions.save({ spec: orNull(text) })}
      />
      <InlineField
        label="Spec task"
        value={ticket.specTask ?? ''}
        placeholder="e.g. T012"
        busy={busy}
        onConflict={actions.conflict}
        onSave={(text) => void actions.save({ specTask: orNull(text) })}
      />
      <InlineField
        label="Touches"
        value={ticket.touches.join(', ')}
        placeholder="paths, comma separated"
        hint="Tickets whose paths overlap get their own worktrees"
        busy={busy}
        wide
        normalize={PATHS}
        onConflict={actions.conflict}
        onSave={(text) => void actions.save({ touches: splitList(text) })}
      />
      <InlineField
        label="Consumes"
        value={ticket.consumes.join('; ')}
        placeholder="interfaces, semicolon separated"
        busy={busy}
        wide
        normalize={INTERFACES}
        onConflict={actions.conflict}
        onSave={(text) => void actions.save({ consumes: splitList(text, ';') })}
      />
      <InlineField
        label="Produces"
        value={ticket.produces.join('; ')}
        placeholder="interfaces, semicolon separated"
        busy={busy}
        wide
        normalize={INTERFACES}
        onConflict={actions.conflict}
        onSave={(text) => void actions.save({ produces: splitList(text, ';') })}
      />
    </>
  );
}
