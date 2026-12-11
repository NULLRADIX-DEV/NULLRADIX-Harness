import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { Link, useNavigate } from 'react-router';
import { Alert } from '../../../shared/ui/Alert';
import { Button } from '../../../shared/ui/Button';
import { Dialog } from '../../../shared/ui/Dialog';
import type { Board } from '../../boards/queries';
import { DependencyGraphDialog } from '../../dependencies/DependencyGraphDialog';
import { docsQuery } from '../queries';
import { documentOf } from './progress';
import { specProgressQuery } from './queries';
import { SpecProgressBar } from './SpecProgressBar';
import './progress.css';

export const NO_SPECS = 'No ticket of this board belongs to a spec yet.';

// The specs of a board with their progress; a spec opens its dependency graph.
export function SpecsDialog({ board, onClose }: { board: Board; onClose: () => void }) {
  const navigate = useNavigate();
  const titleId = useId();
  const specs = useQuery(specProgressQuery(board.projectId, board.id));
  // a list that cannot be read only takes the links to the documents away
  const docs = useQuery(docsQuery(board.projectId, board.id));
  const [graph, setGraph] = useState<string | null>(null);
  const items = specs.data?.items ?? [];

  return (
    <>
      <Dialog
        labelledBy={titleId}
        className="panel db-modal specs-dialog"
        onSubmit={(event) => {
          event.preventDefault();
        }}
        onEscape={onClose}
      >
        <h2 id={titleId}>Specs</h2>
        {specs.isPending && <p className="muted">Loading the specs...</p>}
        {specs.isError && (
          <Alert
            tone="danger"
            title="Could not load the specs."
            onRetry={() => {
              void specs.refetch();
            }}
          />
        )}
        {specs.isSuccess && items.length === 0 && <p className="muted">{NO_SPECS}</p>}
        {items.length > 0 && (
          <ul className="specs-list" aria-label="Specs">
            {items.map((row) => {
              const doc = documentOf(row.spec, docs.data?.items ?? []);
              const link = new URLSearchParams({ board: board.id, path: doc?.path ?? '' });
              return (
                <li key={row.spec} className="specs-item">
                  <div className="specs-item-head">
                    <button
                      type="button"
                      className="specs-name"
                      title="Show the dependencies"
                      onClick={() => {
                        setGraph(row.spec);
                      }}
                    >
                      {row.spec}
                    </button>
                    {doc !== undefined && (
                      <Link
                        to={`/docs?${link.toString()}`}
                        className="specs-open"
                        aria-label={`Open document of ${row.spec}`}
                        onClick={onClose}
                      >
                        Open document
                      </Link>
                    )}
                  </div>
                  <SpecProgressBar counts={row} />
                </li>
              );
            })}
          </ul>
        )}
        <div className="actions">
          <Button type="button" onClick={onClose}>
            Close
          </Button>
        </div>
      </Dialog>
      {graph !== null && (
        <DependencyGraphDialog
          projectId={board.projectId}
          scopes={[{ label: 'Spec', scope: { kind: 'spec', spec: graph } }]}
          onClose={() => {
            setGraph(null);
          }}
          onOpenTicket={(key) => {
            setGraph(null);
            onClose();
            // the link finds the board of the ticket, which a spec can span
            void navigate(`/open/ticket/${key}`);
          }}
        />
      )}
    </>
  );
}
