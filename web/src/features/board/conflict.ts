import type { TicketChange, TicketStatus } from '../tickets/queries';
import { FIELD_LABELS } from './history';

// A change that lost to a newer version, sent on `version` (null: never sent).
export type TicketConflict =
  | { kind: 'save'; change: TicketChange; version: number | null }
  | { kind: 'move'; status: TicketStatus; acceptance?: string; version: number };

// How the person settled a conflict; editors of `fields` react once per `epoch`.
export interface Resolved {
  epoch: number;
  fields: readonly string[];
  outcome: 'reloaded' | 'kept';
}

export const NO_RESOLUTION: Resolved = { epoch: 0, fields: [], outcome: 'reloaded' };

// The daemon names a dependency change by its direction; the person sees one field.
const FIELD_OF: Readonly<Record<string, string>> = {
  dependsOnAdd: 'dependsOn',
  dependsOnRemove: 'dependsOn',
};

// The newer version the change lost to is here, so the change can go out again on it.
export function isLoaded(conflict: TicketConflict, version: number): boolean {
  return conflict.version === null || version > conflict.version;
}

// The fields a conflicting change would write.
export function conflictFields(conflict: TicketConflict): string[] {
  const names =
    conflict.kind === 'save'
      ? Object.keys(conflict.change)
      : ['status', ...(conflict.acceptance === undefined ? [] : ['acceptance'])];
  return [...new Set(names.map((name) => FIELD_OF[name] ?? name))];
}

// The fields as the person knows them, for the line that says what is not saved.
export function conflictLabels(conflict: TicketConflict): string {
  return conflictFields(conflict)
    .map((name) => FIELD_LABELS[name] ?? name)
    .join(', ');
}
