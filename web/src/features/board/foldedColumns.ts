import { useQueryClient } from '@tanstack/react-query';
import { useCallback, useMemo } from 'react';
import {
  INTERFACE_DEFAULTS,
  interfaceKeys,
  readCachedSettings,
  useInterfaceSettings,
  useUpdateInterface,
  type InterfaceSettings,
} from '../../shared/lib/interfaceSettings';
import type { Column } from '../tickets/queries';

// Columns that start folded away until a board remembers its own choice.
export const FOLDED_BY_DEFAULT: readonly Column[] = ['done', 'not-needed'];

function foldedOf(settings: InterfaceSettings, boardId: string): readonly Column[] {
  return settings.foldedColumns[boardId] ?? FOLDED_BY_DEFAULT;
}

// Folded columns of one board, kept with the interface settings of the installation.
export function useFoldedColumns(boardId: string): [ReadonlySet<Column>, (column: Column) => void] {
  const settings = useInterfaceSettings();
  const queryClient = useQueryClient();
  const update = useUpdateInterface();
  const folded = useMemo(() => new Set(foldedOf(settings, boardId)), [settings, boardId]);
  const toggle = useCallback(
    (column: Column) => {
      // the latest answer, so two quick toggles both count
      const latest =
        queryClient.getQueryData<InterfaceSettings>(interfaceKeys.all) ??
        readCachedSettings() ??
        INTERFACE_DEFAULTS;
      const before = foldedOf(latest, boardId);
      const next = before.includes(column)
        ? before.filter((item) => item !== column)
        : [...before, column];
      update({ foldedColumns: { [boardId]: next } });
    },
    [queryClient, update, boardId],
  );
  return [folded, toggle];
}
