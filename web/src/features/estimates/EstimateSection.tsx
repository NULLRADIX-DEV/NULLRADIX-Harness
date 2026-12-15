import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { boardsQuery } from '../boards/queries';
import type { Ticket } from '../tickets/queries';
import { EstimateSplitDialog } from '../ticketDrafts/EstimateSplitDialog';
import { EstimateDialog, takesChange } from './EstimateDialog';
import { EstimateFacts } from './EstimateFacts';
import { ESTIMATE_MESSAGES } from './messages';
import { useConfirmEstimate, useEstimate, useStartEstimate } from './queries';
import './estimates.css';

// A planned ticket with a plan can be estimated; the confirmation needs a planned ticket too.
function canEstimate(ticket: Ticket): boolean {
  return ticket.status === 'planned' && ticket.plan.trim() !== '';
}

// The estimate of a ticket: what the model made of its plan, with the ways to confirm it.
export function EstimateSection({ ticket }: { ticket: Ticket }) {
  const query = useEstimate(ticket.key);
  const boards = useQuery(boardsQuery());
  const start = useStartEstimate();
  const confirm = useConfirmEstimate();
  const [dialog, setDialog] = useState<'change' | 'split' | null>(null);
  const [asking, setAsking] = useState(false);
  const estimate = query.data;
  const may = canEstimate(ticket);
  if (!may && (estimate === undefined || estimate === null)) return null;
  const board = boards.data?.find((each) => each.id === ticket.boardId);
  // only the error of the last action shows: the other mutation is reset before a new one
  const error =
    problemMessage(start.error, ESTIMATE_MESSAGES, 'Could not start the estimate.') ??
    problemMessage(confirm.error, ESTIMATE_MESSAGES, 'Could not confirm the estimate.');
  const planned = ticket.status === 'planned';
  const state = estimate?.state;
  const running = state === 'running' || start.isPending;
  const changeable = estimate != null && planned && takesChange(estimate);
  const parts = estimate?.split.length ?? 0;

  function estimateAgain() {
    confirm.reset();
    setAsking(false);
    start.mutate(ticket.key);
  }

  return (
    <section className="db-side-section" aria-label="Estimate">
      <h3 className="db-side-title">Estimate</h3>
      <div className="db-planning">
        {estimate != null && <EstimateFacts estimate={estimate} />}
        {estimate == null && query.isSuccess && <p className="muted">No estimate yet.</p>}
        <div className="db-work-actions">
          {estimate != null && changeable && state === 'proposed' && (
            <Button
              type="button"
              className="small"
              variant="primary"
              disabled={confirm.isPending}
              onClick={() => {
                start.reset();
                confirm.mutate({ ticketKey: ticket.key, version: estimate.version, change: {} });
              }}
            >
              Confirm
            </Button>
          )}
          {changeable && (
            <Button
              type="button"
              className="small"
              onClick={() => {
                setDialog('change');
              }}
            >
              {state === 'failed' ? 'Set by hand' : 'Change'}
            </Button>
          )}
          {may && (
            <Button
              type="button"
              className="small"
              disabled={!query.isSuccess || running}
              onClick={() => {
                // a confirmed estimate is replaced by a new proposal: ask first
                if (state === 'confirmed') setAsking(true);
                else estimateAgain();
              }}
            >
              {running ? 'Estimating...' : estimate == null ? 'Estimate' : 'Estimate again'}
            </Button>
          )}
          {changeable && parts >= 2 && (
            <Button
              type="button"
              className="small"
              disabled={board === undefined}
              onClick={() => {
                setDialog('split');
              }}
            >
              Split
            </Button>
          )}
        </div>
        {asking && (
          <div role="alertdialog" aria-label="Estimate again" className="actions">
            <span>A new estimate replaces the confirmed one. Go on?</span>
            <Button type="button" variant="primary" className="small" onClick={estimateAgain}>
              Replace it
            </Button>
            <Button
              type="button"
              className="small"
              autoFocus
              onClick={() => {
                setAsking(false);
              }}
            >
              Keep it
            </Button>
          </div>
        )}
        <FormError message={error} />
      </div>
      {dialog === 'change' && (
        <EstimateDialog
          ticketKey={ticket.key}
          status={ticket.status}
          onSplit={() => {
            setDialog('split');
          }}
          onClose={() => {
            setDialog(null);
          }}
        />
      )}
      {dialog === 'split' && estimate != null && board !== undefined && (
        <EstimateSplitDialog
          ticketKey={ticket.key}
          estimate={estimate}
          board={board}
          onClose={() => {
            setDialog(null);
          }}
        />
      )}
    </section>
  );
}
