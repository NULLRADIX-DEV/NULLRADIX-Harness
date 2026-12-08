import { useMemo } from 'react';
import { useInterfaceSettings } from '../../shared/lib/interfaceSettings';
import { COLUMNS } from '../tickets/labels';
import type { Column } from '../tickets/queries';

// The columns the person left off the board; their tickets stay found by search and the palette.
export function useHiddenColumns(): ReadonlySet<Column> {
  const { hideNotNeeded, hideInPlanning } = useInterfaceSettings();
  return useMemo(() => {
    const hidden = new Set<Column>();
    if (hideInPlanning) hidden.add('in-planning');
    if (hideNotNeeded) hidden.add('not-needed');
    return hidden;
  }, [hideNotNeeded, hideInPlanning]);
}

export function shownColumns(hidden: ReadonlySet<Column>): readonly Column[] {
  return COLUMNS.filter((column) => !hidden.has(column));
}
