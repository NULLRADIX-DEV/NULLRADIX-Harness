import { useQuery } from '@tanstack/react-query';
import { useBlocker, useNavigate } from 'react-router';
import { IconButton } from '../../shared/ui/IconButton';
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from 'react';
import { problemFix } from '../../shared/api/problemFixes';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { FormError } from '../../shared/ui/FormError';
import { inPopover } from '../../shared/ui/popover';
import { inSelectList } from '../../shared/ui/Select';
import { inToast, useToast } from '../../shared/ui/Toast';
import { boardsQuery, type Board } from '../boards/queries';
import { LeaveDialog } from '../settings/LeaveDialog';
import { UnsavedContext, useUnsavedChanges, type UnsavedApi } from '../settings/unsaved';
import { ticketQuery, type Ticket, type TicketDetail, type TicketStatus } from '../tickets/queries';
import { TICKET_PARAM } from './BoardPage';
import { AcceptanceDialog } from './AcceptanceDialog';
import { isModalOpen } from '../../shared/ui/Dialog';
import { conflictLabels, isLoaded, type TicketConflict } from './conflict';
import { loadProblem, RESOLVE_FIRST, ticketProblem } from './messages';
import { moveTargets, MoveTicketDialog } from './MoveTicketDialog';
import { TicketDependencies } from './TicketDependencies';
import { EstimateSection } from '../estimates/EstimateSection';
import { TicketPlanning } from './TicketPlanning';
import { TicketProperties } from './TicketProperties';
import { TicketTabs, type TabKey } from './TicketTabs';
import { TicketSessions } from './TicketSessions';
import { TicketWork } from './TicketWork';
import { writes } from './conflict';
import { InlineDraftContext, useDraft, useInlineDirty, useResolved } from './useDraft';
import { useTicketActions, type TicketActions } from './useTicketActions';
import { Button } from '../../shared/ui/Button';
import { ResizeHandle } from '../../shared/ui/ResizeHandle';
import { PANEL_MIN, panelWidthSetting } from './panelWidth';
import { useShortcut } from '../palette/shortcuts';
import type { Neighbours } from './columnNeighbours';

const DISCARD_TICKET = 'This ticket has unsaved changes. Discard them and close it?';

function oneLine(text: string): string {
  return text.replace(/[ \t]*\r?\n[ \t]*/g, ' ');
}

// The title grows with its text; Enter or leaving the field saves it.
function TitleField({ ticket, actions }: { ticket: Ticket; actions: TicketActions }) {
  const { draft, setDraft, behind, reset, keep } = useDraft(ticket.title);
  const dirty = draft !== ticket.title;
  useInlineDirty(dirty);
  useResolved(actions.resolved, ['title'], (outcome, kept) => {
    if (outcome === 'reloaded') reset();
    else keep((text) => writes({ title: text }, kept));
  });

  function commit() {
    if (draft.trim() === '' || !dirty) return;
    if (behind) actions.conflict({ title: draft });
    else void actions.save({ title: draft });
  }

  return (
    <textarea
      className="db-title"
      aria-label="Title"
      data-inline-dirty={dirty ? '' : undefined}
      rows={1}
      value={draft}
      onChange={(event) => {
        setDraft(oneLine(event.target.value));
      }}
      onBlur={() => {
        if (!actions.busy) commit();
      }}
      onKeyDown={(event) => {
        if (event.key !== 'Enter') return;
        event.preventDefault();
        if (!actions.saving) commit();
      }}
    />
  );
}

type SaveState = 'saved' | 'saving' | 'dirty' | 'error';

const SAVE_LABELS: Record<SaveState, string> = {
  saved: 'Saved',
  saving: 'Saving...',
  dirty: 'Unsaved changes',
  error: 'Save failed',
};

function CopyId({ ticketKey }: { ticketKey: string }) {
  const toast = useToast();
  return (
    <button
      type="button"
      className="db-copy-id"
      onClick={() => {
        navigator.clipboard.writeText(ticketKey).then(
          () => {
            toast({ message: `${ticketKey} copied`, tone: 'success' });
          },
          () => {
            toast({ message: `Could not copy ${ticketKey}`, tone: 'danger' });
          },
        );
      }}
    >
      Copy ID
    </button>
  );
}

function PanelHead({
  ticketKey,
  meta,
  saveState,
  onClose,
  children,
}: {
  ticketKey: string;
  meta?: ReactNode;
  saveState?: SaveState;
  onClose: () => void;
  children?: ReactNode;
}) {
  return (
    <div className="db-panel-head">
      <IconButton
        icon="close"
        label="Close"
        variant="ghost"
        className="db-panel-close"
        onClick={onClose}
      />
      <div className="db-panel-heading">
        <div className="db-panel-meta">
          <span className="card-id">{ticketKey}</span>
          <CopyId ticketKey={ticketKey} />
          {meta && <span className="muted">{meta}</span>}
          {saveState && (
            <span
              className="db-save-state"
              role="status"
              aria-label="Ticket save state"
              data-state={saveState}
            >
              {SAVE_LABELS[saveState]}
            </span>
          )}
        </div>
        {children}
      </div>
    </div>
  );
}

const SAVE_FIRST = 'Save or discard your changes first';

// Moves the ticket to another board of its project, then leaves the panel, as the card is gone.
function MoveTicket({
  ticket,
  boards,
  actions,
  hasDrafts,
  onMoved,
}: {
  ticket: Ticket;
  boards: readonly Board[] | undefined;
  actions: TicketActions;
  hasDrafts: boolean;
  onMoved: (boardId: string) => void;
}) {
  const hint = useId();
  const [open, setOpen] = useState(false);
  const [moving, setMoving] = useState(false);
  const targets = boards ? moveTargets(ticket, boards) : [];
  const blocked = hasDrafts || actions.busy || boards === undefined;

  async function move(board: Board) {
    setMoving(true);
    const moved = await actions.save({ boardId: board.id });
    setMoving(false);
    setOpen(false);
    if (moved) onMoved(board.id);
  }

  return (
    <div className="db-panel-move">
      <Button
        type="button"
        disabled={blocked}
        {...(hasDrafts ? { 'aria-describedby': hint } : {})}
        onClick={() => {
          setOpen(true);
        }}
      >
        Move to board
      </Button>
      {hasDrafts && (
        <p id={hint} className="muted">
          {SAVE_FIRST}
        </p>
      )}
      {open && (
        <MoveTicketDialog
          ticket={ticket}
          targets={targets}
          busy={moving}
          onMove={(board) => {
            void move(board);
          }}
          onCancel={() => {
            setOpen(false);
          }}
        />
      )}
    </div>
  );
}

function DeleteTicket({
  ticket,
  actions,
  onDeleted,
}: {
  ticket: Ticket;
  actions: TicketActions;
  onDeleted: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  if (!confirming) {
    return (
      <div className="db-panel-foot">
        <Button
          type="button"
          variant="danger"
          onClick={() => {
            setConfirming(true);
          }}
        >
          Delete ticket
        </Button>
      </div>
    );
  }
  return (
    <div className="db-panel-foot">
      <div
        role="alertdialog"
        aria-label={`Delete ${ticket.key}`}
        className="actions"
        onKeyDown={(event) => {
          if (event.key !== 'Escape') return;
          event.stopPropagation();
          setConfirming(false);
        }}
      >
        <span>Delete {ticket.key}?</span>
        <Button
          type="button"
          variant="danger"
          disabled={actions.busy}
          onClick={() => {
            void actions.remove().then((removed) => {
              if (removed) onDeleted();
            });
          }}
        >
          Delete
        </Button>
        <Button
          type="button"
          autoFocus
          onClick={() => {
            setConfirming(false);
          }}
        >
          Cancel
        </Button>
      </div>
    </div>
  );
}

// The choice after a save met a newer version; the focus goes back to where the person was.
function ConflictBar({
  ticket,
  actions,
  choice,
  onMoved,
}: {
  ticket: Ticket;
  actions: TicketActions;
  choice: TicketConflict;
  onMoved: (boardId: string) => void;
}) {
  const [opener] = useState(() => document.activeElement);
  // the change is not saved yet, so leaving the ticket asks first
  useUnsavedChanges(true);
  function back() {
    if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
  }

  return (
    <>
      <ConflictChoice
        label="Save conflict"
        message={`${ticket.key} changed in the meantime. Nothing was overwritten. ${conflictLabels(choice)} not saved yet.`}
        reloadLabel="Load current"
        busy={actions.saving}
        loaded={isLoaded(choice, ticket.version)}
        autoFocus
        onReload={() => {
          actions.loadCurrent();
          back();
        }}
        onKeep={() => {
          void actions.keepMine().then((kept) => {
            if (!kept) return;
            if (choice.kind === 'save' && typeof choice.change.boardId === 'string') {
              onMoved(choice.change.boardId);
            } else back();
          });
        }}
      />
      {actions.refused && (
        <p className="muted" role="status">
          {RESOLVE_FIRST}
        </p>
      )}
    </>
  );
}

function TicketView({
  detail,
  commentId,
  loadError,
  onClose,
  onDeleted,
  onMoved,
  onOpen,
  pendingSave,
  hasDrafts,
}: {
  detail: TicketDetail;
  commentId: string | null;
  loadError: string | null;
  onClose: () => void;
  onDeleted: () => void;
  onMoved: () => void;
  onOpen: (key: string) => void;
  pendingSave: RefObject<Promise<boolean> | null>;
  hasDrafts: boolean;
}) {
  const { ticket } = detail;
  const actions = useTicketActions(ticket, pendingSave);
  const boards = useQuery(boardsQuery());
  const toast = useToast();
  const navigate = useNavigate();
  const [askAcceptance, setAskAcceptance] = useState(false);
  const [tab, setTab] = useState<TabKey>(commentId === null ? 'description' : 'comments');
  let saveState: SaveState = 'saved';
  if (actions.saving) saveState = 'saving';
  else if (actions.saveFailed || actions.choice !== null) saveState = 'error';
  else if (hasDrafts) saveState = 'dirty';

  // The card has left this board: say where it went and leave the panel.
  function moved(boardId: string) {
    const name = boards.data?.find((each) => each.id === boardId)?.name ?? 'another board';
    toast({
      message: `${ticket.key} moved to ${name}.`,
      action: {
        label: 'Open',
        onAction: () => {
          void navigate(`/open/ticket/${ticket.key}`);
        },
      },
    });
    onMoved();
  }

  function changeStatus(status: TicketStatus) {
    if (status === ticket.status) return;
    if (status === 'done' && ticket.acceptance.trim() === '') setAskAcceptance(true);
    else void actions.move(status);
  }

  return (
    <>
      <PanelHead
        ticketKey={ticket.key}
        saveState={saveState}
        meta={
          <>
            Version {ticket.version} &middot; created by {ticket.createdByName}
          </>
        }
        onClose={onClose}
      >
        <TitleField ticket={ticket} actions={actions} />
      </PanelHead>
      <div className="db-panel-body">
        <div className="db-panel-main">
          {actions.choice !== null && (
            <ConflictBar
              ticket={ticket}
              actions={actions}
              choice={actions.choice}
              onMoved={moved}
            />
          )}
          <FormError
            message={loadError ?? ticketProblem(actions.failure, ticket)}
            fix={loadError ? null : problemFix(actions.failure, { boardId: ticket.boardId })}
          />
          <TicketTabs
            detail={detail}
            actions={actions}
            active={tab}
            onActive={setTab}
            commentId={commentId}
          />
          <TicketProperties ticket={ticket} actions={actions} onStatus={changeStatus} />
        </div>
        <div className="db-panel-side">
          <TicketPlanning ticket={ticket} />
          <EstimateSection ticket={ticket} />
          <TicketDependencies ticket={ticket} actions={actions} onOpen={onOpen} />
          <TicketWork
            ticket={ticket}
            onShowDiff={
              ticket.branch
                ? () => {
                    setTab('review');
                  }
                : undefined
            }
          />
          <TicketSessions ticketKey={ticket.key} />
          <MoveTicket
            ticket={ticket}
            boards={boards.data}
            actions={actions}
            hasDrafts={hasDrafts}
            onMoved={moved}
          />
          <DeleteTicket ticket={ticket} actions={actions} onDeleted={onDeleted} />
        </div>
      </div>
      {askAcceptance && (
        <AcceptanceDialog
          ticketKey={ticket.key}
          onCancel={() => {
            setAskAcceptance(false);
          }}
          onConfirm={(acceptance) => {
            setAskAcceptance(false);
            void actions.move('done', acceptance);
          }}
        />
      )}
    </>
  );
}

// The board stays interactive around the ticket panel.
export function TicketPanel({
  ticketKey,
  neighbours,
  commentId,
  onClose,
  onRemoved,
  onOpen,
}: {
  ticketKey: string;
  neighbours?: Neighbours;
  // a comment a link points at; the panel opens on the comments with it marked
  commentId?: string | null;
  onClose: () => void;
  // the ticket was deleted; the address may be replaced then, as nothing is left to go back to
  onRemoved?: () => void;
  onOpen: (key: string) => void;
}) {
  const { status, data, error } = useQuery(ticketQuery(ticketKey));
  const ref = useRef<HTMLElement>(null);
  const width = panelWidthSetting.use();
  const pendingSave = useRef<Promise<boolean> | null>(null);
  const drafts = useRef(new Set<string>());
  const inlineDrafts = useRef(new Set<string>());
  const [hasDrafts, setHasDrafts] = useState(false);
  const [leaving, setLeaving] = useState<{ message: string; leave: () => void } | null>(null);
  // an outside click waits for its save to show in the panel, unless the person comes back
  const [closeWhenSaved, setCloseWhenSaved] = useState<'waiting' | 'saved' | null>(null);
  const reportInlineDraft = useCallback((reporter: string, dirty: boolean) => {
    if (dirty) inlineDrafts.current.add(reporter);
    else inlineDrafts.current.delete(reporter);
    setHasDrafts(drafts.current.size > 0 || inlineDrafts.current.size > 0);
  }, []);
  // set while a confirmed leave navigates, so the blocker does not ask again
  const confirmed = useRef(false);
  const blocker = useBlocker(({ currentLocation, nextLocation }) => {
    if (confirmed.current || drafts.current.size === 0) return false;
    const next = new URLSearchParams(nextLocation.search).get(TICKET_PARAM);
    return next !== ticketKey || nextLocation.pathname !== currentLocation.pathname;
  });
  const unsaved = useMemo<UnsavedApi>(
    () => ({
      report(reporter, dirty) {
        if (dirty) drafts.current.add(reporter);
        else drafts.current.delete(reporter);
        setHasDrafts(drafts.current.size > 0 || inlineDrafts.current.size > 0);
      },
      ask(message, leave) {
        setLeaving({ message, leave });
      },
    }),
    [],
  );

  useEffect(() => {
    const node = ref.current;
    const previous = document.activeElement;
    if (node && !node.contains(previous)) node.focus();
    return () => {
      const active = document.activeElement;
      if (active !== document.body && !node?.contains(active)) return;
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  }, []);

  useEffect(() => {
    if (!hasDrafts) return;
    const warn = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    window.addEventListener('beforeunload', warn);
    return () => {
      window.removeEventListener('beforeunload', warn);
    };
  }, [hasDrafts]);

  function unguarded(leave: () => void) {
    confirmed.current = true;
    try {
      leave();
    } finally {
      confirmed.current = false;
    }
  }

  function leaveTicket(leave: () => void) {
    if (drafts.current.size > 0) {
      unsaved.ask(DISCARD_TICKET, leave);
      return;
    }
    const active = document.activeElement;
    if (active instanceof HTMLElement && ref.current?.contains(active)) active.blur();
    leave();
  }

  function close() {
    leaveTicket(onClose);
  }

  function go(key: string | null | undefined) {
    if (key)
      leaveTicket(() => {
        onOpen(key);
      });
  }
  useShortcut({
    keys: 'j',
    label: 'Next ticket in the column',
    group: 'Ticket panel',
    run: () => {
      go(neighbours?.next);
    },
  });
  useShortcut({
    keys: 'k',
    label: 'Previous ticket in the column',
    group: 'Ticket panel',
    run: () => {
      go(neighbours?.previous);
    },
  });

  const dismissOutside = useEffectEvent((event: MouseEvent, previous: HTMLElement | null) => {
    if (drafts.current.size > 0) {
      // a link goes on to the navigation guard
      if (event.target instanceof Element && event.target.closest('a[href]')) return;
      event.preventDefault();
      event.stopPropagation();
      previous?.focus();
    } else if (pendingSave.current || ref.current?.querySelector('[data-inline-dirty]')) {
      event.preventDefault();
      event.stopPropagation();
      const active = document.activeElement;
      if (active instanceof HTMLElement && ref.current?.contains(active)) active.blur();
      const save = pendingSave.current;
      if (!save) {
        previous?.focus();
        unsaved.ask(DISCARD_TICKET, onClose);
        return;
      }
      setCloseWhenSaved('waiting');
      void save.then((saved) => {
        setCloseWhenSaved((current) => (current === 'waiting' && saved ? 'saved' : null));
      });
      return;
    }
    close();
  });

  const closeOnceShown = useEffectEvent(() => {
    if (pendingSave.current) return;
    if (ref.current?.querySelector('[data-inline-dirty]') || isModalOpen()) return;
    setCloseWhenSaved(null);
    close();
  });

  // the saved ticket reaches the fields in a later render than the save itself
  useEffect(() => {
    if (closeWhenSaved === 'saved') closeOnceShown();
  }, [closeWhenSaved, data]);

  useEffect(() => {
    const node = ref.current;
    if (!node) return;
    let pressedOutside = false;
    let previous: HTMLElement | null = null;
    const outside = (event: Event) =>
      !event.composedPath().includes(node) &&
      !isModalOpen() &&
      !inSelectList(event) &&
      !inPopover(event) &&
      !inToast(event);
    const press = (event: PointerEvent) => {
      pressedOutside = event.isPrimary && event.button === 0 && outside(event);
      if (event.composedPath().includes(node)) setCloseWhenSaved(null);
      const active = document.activeElement;
      previous = active instanceof HTMLElement && node.contains(active) ? active : null;
    };
    function release(event: PointerEvent) {
      if (!outside(event)) pressedOutside = false;
    }
    function cancel() {
      pressedOutside = false;
    }
    function click(event: MouseEvent) {
      const dismiss = pressedOutside && outside(event);
      pressedOutside = false;
      if (dismiss) dismissOutside(event, previous);
    }
    document.addEventListener('pointerdown', press, true);
    document.addEventListener('pointerup', release, true);
    document.addEventListener('pointercancel', cancel, true);
    document.addEventListener('click', click, true);
    return () => {
      document.removeEventListener('pointerdown', press, true);
      document.removeEventListener('pointerup', release, true);
      document.removeEventListener('pointercancel', cancel, true);
      document.removeEventListener('click', click, true);
    };
  }, []);

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    setCloseWhenSaved(null);
    if (event.key === 'Escape') close();
  }

  return (
    <aside
      ref={ref}
      tabIndex={-1}
      className="db-panel"
      role="dialog"
      aria-modal="false"
      aria-label={`Ticket ${ticketKey}`}
      style={
        width === null ? undefined : ({ '--db-panel-width': `${String(width)}px` } as CSSProperties)
      }
      onKeyDown={onKeyDown}
    >
      <ResizeHandle
        className="db-panel-resize"
        label="Resize the ticket panel"
        grow={-1}
        value={width}
        bounds={() => ({ min: PANEL_MIN, max: Math.max(PANEL_MIN, window.innerWidth - 24) })}
        measure={() => ref.current?.getBoundingClientRect().width ?? PANEL_MIN}
        onLive={(px) => {
          if (px === null) ref.current?.style.removeProperty('--db-panel-width');
          else ref.current?.style.setProperty('--db-panel-width', `${String(px)}px`);
        }}
        onCommit={panelWidthSetting.set}
      />
      <UnsavedContext value={unsaved}>
        <InlineDraftContext value={reportInlineDraft}>
          {data ? (
            <TicketView
              detail={data}
              commentId={commentId ?? null}
              loadError={status === 'error' ? loadProblem(error) : null}
              onClose={close}
              onDeleted={() => {
                unguarded(onRemoved ?? onClose);
              }}
              onMoved={() => {
                unguarded(onRemoved ?? onClose);
              }}
              pendingSave={pendingSave}
              hasDrafts={hasDrafts}
              onOpen={(key) => {
                leaveTicket(() => {
                  onOpen(key);
                });
              }}
            />
          ) : (
            <>
              <PanelHead ticketKey={ticketKey} onClose={close} />
              <div className="db-panel-state">
                {status === 'pending' ? (
                  <p className="muted">Loading ticket...</p>
                ) : (
                  <FormError message={loadProblem(error)} />
                )}
              </div>
            </>
          )}
        </InlineDraftContext>
      </UnsavedContext>
      {blocker.state === 'blocked' ? (
        <LeaveDialog
          message={DISCARD_TICKET}
          onStay={() => {
            blocker.reset();
          }}
          onLeave={() => {
            blocker.proceed();
          }}
        />
      ) : (
        leaving && (
          <LeaveDialog
            message={leaving.message}
            onStay={() => {
              setLeaving(null);
            }}
            onLeave={() => {
              setLeaving(null);
              unguarded(leaving.leave);
            }}
          />
        )
      )}
    </aside>
  );
}
