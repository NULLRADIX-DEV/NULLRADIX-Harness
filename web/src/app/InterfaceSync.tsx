import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useRef } from 'react';
import { boardsQuery } from '../features/boards/queries';
import { useApplyFontScale } from '../shared/lib/fontScale';
import {
  hasPendingPatch,
  interfaceQuery,
  useUpdateInterface,
} from '../shared/lib/interfaceSettings';
import { forgetLocalValues, holdsFoldedColumns, readLocalValues } from './localInterfaceMove';

// The first answer saying nothing was saved yet takes over what this browser still holds.
function useMoveLocalValues(): void {
  const saved = useQuery(interfaceQuery()).data?.saved;
  const queryClient = useQueryClient();
  const update = useUpdateInterface();
  const started = useRef(false);
  useEffect(() => {
    if (saved !== false || started.current) return;
    started.current = true;
    void (async () => {
      let boards: ReadonlySet<string> = new Set();
      if (holdsFoldedColumns()) {
        try {
          boards = new Set((await queryClient.query(boardsQuery())).map((board) => board.id));
        } catch {
          // the next visit tries again
          started.current = false;
          return;
        }
      }
      const { patch, keys } = readLocalValues(boards);
      if (keys.length === 0) return;
      if (Object.keys(patch).length === 0) {
        forgetLocalValues(keys);
        return;
      }
      // a choice made meanwhile, here or in another window, outranks the old values
      const now = await queryClient.query({ ...interfaceQuery(), staleTime: 0 }).catch(() => {
        return undefined;
      });
      if (hasPendingPatch(queryClient) || now?.saved) {
        forgetLocalValues(keys);
        return;
      }
      if (!now) {
        // the next visit tries again
        started.current = false;
        return;
      }
      update(patch, {
        onSuccess: () => {
          forgetLocalValues(keys);
        },
      });
    })();
  }, [saved, queryClient, update]);
}

// Keeps the page in line with the interface settings: the root element and the first move.
export function InterfaceSync() {
  useApplyFontScale();
  useMoveLocalValues();
  return null;
}
