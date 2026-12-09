import { useQuery, useQueryClient, type UseQueryResult } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { problemMessage } from '../../shared/api/problemMessage';
import { FormError } from '../../shared/ui/FormError';
import { DispatcherOverview } from './DispatcherOverview';
import { dispatcherConfigQuery, dispatcherKeys } from './queries';
import { nextEdgeDelay } from './statusEdge';
import {
  dispatcherStatusQuery,
  useDispatcherCommands,
  type DispatcherCommand,
  type DispatcherStatus,
} from './statusQueries';
import './dispatcher.css';

export function stateLabel(status: DispatcherStatus): string {
  switch (status.state) {
    case 'off':
      return 'Off';
    case 'idle':
      return 'Idle';
    case 'running':
      return `Running ${String(status.active)}/${String(status.wip)}`;
    case 'paused':
      return 'Paused';
    case 'budget':
      return 'Budget reached';
    case 'outside-window':
      return 'Outside window';
  }
}

// The state depends on the clock: refetch once the pause or the window edge has passed.
const EDGE_MARGIN_MS = 1000;
const MAX_TIMER_MS = 2_147_483_647;

function useRefetchAtEdge(status: UseQueryResult<DispatcherStatus>) {
  const queryClient = useQueryClient();
  const config = useQuery(dispatcherConfigQuery());
  const pausedUntil = status.data?.pausedUntil;
  const window = config.data?.config.window;
  const from = window?.from;
  const to = window?.to;
  useEffect(() => {
    const edge = from !== undefined && to !== undefined ? { from, to } : null;
    const delay = nextEdgeDelay(new Date(), pausedUntil, edge);
    if (delay === null) return undefined;
    const timer = setTimeout(
      () => {
        void queryClient.invalidateQueries({ queryKey: dispatcherKeys.status() });
      },
      Math.min(delay + EDGE_MARGIN_MS, MAX_TIMER_MS),
    );
    return () => {
      clearTimeout(timer);
    };
  }, [queryClient, pausedUntil, from, to, status.dataUpdatedAt]);
}

// With a board, the overview shows the readiness of the board's tickets only.
export function DispatcherIndicator({ boardId = null }: { boardId?: string | null }) {
  const status = useQuery(dispatcherStatusQuery());
  useRefetchAtEdge(status);
  const commands = useDispatcherCommands();
  const [open, setOpen] = useState(false);
  const [overview, setOverview] = useState(false);
  const data = status.data;
  if (!data) return null;

  const paused = data.state === 'paused';

  function act(command: DispatcherCommand) {
    setOpen(false);
    commands.run(command);
  }

  return (
    <div className="dispatcher-indicator">
      <button
        type="button"
        className={`btn dispatcher-state is-${data.state}`}
        title={data.message}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
        }}
      >
        Dispatcher: {stateLabel(data)}
      </button>
      {open && (
        <div className="menu align-end" role="menu">
          <button
            type="button"
            role="menuitem"
            className="btn"
            onClick={() => {
              setOpen(false);
              setOverview(true);
            }}
          >
            Overview
          </button>
          {data.state === 'budget' && (
            <Link
              role="menuitem"
              className="btn"
              to="/costs"
              onClick={() => {
                setOpen(false);
              }}
            >
              Costs and budgets
            </Link>
          )}
          <button
            type="button"
            role="menuitem"
            className="btn"
            disabled={commands.busy}
            onClick={() => {
              act(data.enabled ? 'disable' : 'enable');
            }}
          >
            {data.enabled ? 'Disable' : 'Enable'}
          </button>
          {paused ? (
            <button
              type="button"
              role="menuitem"
              className="btn"
              disabled={commands.busy}
              onClick={() => {
                act('resume');
              }}
            >
              Resume
            </button>
          ) : (
            <button
              type="button"
              role="menuitem"
              className="btn"
              disabled={commands.busy}
              onClick={() => {
                act('pause');
              }}
            >
              Pause 1 h
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            className="btn"
            disabled={commands.busy}
            onClick={() => {
              act('pass');
            }}
          >
            Run pass now
          </button>
        </div>
      )}
      <FormError message={problemMessage(commands.error, {}, 'The dispatcher request failed.')} />
      {overview && (
        <DispatcherOverview
          boardId={boardId}
          onClose={() => {
            setOverview(false);
          }}
        />
      )}
    </div>
  );
}
