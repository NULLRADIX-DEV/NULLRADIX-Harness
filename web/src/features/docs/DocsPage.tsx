import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { useSearchParams } from 'react-router';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { BoardManagerDialog } from '../board/BoardManagerDialog';
import { pickBoard } from '../board/boardChoice';
import { useBoardChoice } from '../board/useBoardChoice';
import { boardsQuery } from '../boards/queries';
import { DocsBench } from './DocsBench';
import './docs.css';

export const BOARD_PARAM = 'board';

// The documents of a board: a tree to pick from, the open document and its contents.
export function DocsPage() {
  const boards = useQuery(boardsQuery());
  const choice = useBoardChoice();
  const [params] = useSearchParams();
  const [managing, setManaging] = useState(false);
  // lives here, not in the bench, so a change of board does not bring the menu back
  const [shellRefused, setShellRefused] = useState(false);
  // the address names the board for this view; the shared choice stays as it is
  const board = boards.data ? pickBoard(boards.data, params.get(BOARD_PARAM) ?? choice) : undefined;

  return (
    <div className="page docs-page">
      {board === undefined && <h1 className="page-title">Docs</h1>}
      {boards.isPending && (
        <SkeletonGroup label="the documents" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="160px" />
        </SkeletonGroup>
      )}
      {boards.isError && (
        <Alert
          tone="danger"
          title="Could not load the boards."
          onRetry={() => {
            void boards.refetch();
          }}
        />
      )}
      {boards.data?.length === 0 && (
        <EmptyState
          title="There is no board yet."
          hint="The documents of a board come from its repository."
          action={
            <Button
              onClick={() => {
                setManaging(true);
              }}
            >
              Manage boards
            </Button>
          }
        />
      )}
      {boards.data !== undefined && board !== undefined && (
        <DocsBench
          key={board.id}
          board={board}
          boards={boards.data}
          shellRefused={shellRefused}
          onShellRefused={() => {
            setShellRefused(true);
          }}
        />
      )}
      {managing && (
        <BoardManagerDialog
          onClose={() => {
            setManaging(false);
          }}
        />
      )}
    </div>
  );
}
