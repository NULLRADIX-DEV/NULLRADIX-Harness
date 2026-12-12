import { useQuery } from '@tanstack/react-query';
import { useEffect, useId, useRef, useState, type SubmitEvent } from 'react';
import {
  canAnnounceUpdates,
  dismissUpdate,
  dismissWhatsNew,
  installUpdate,
  updateNotice,
  UpdateOfferChangedError,
  type UpdateNote,
} from '../../shared/lib/desktop';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { MarkdownView } from '../markdown/lazy';
import './updateNotice.css';

const REFRESH_MS = 10 * 60 * 1000;
// while an install runs the page waits for its end
const INSTALL_WATCH_MS = 2000;

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : 'The desktop app did not answer.';
}

// What the person reads when the desktop app could not be asked, with the way to ask again.
function AskProblem({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return (
    <Alert
      role="note"
      tone="warning"
      title="Updates could not be checked"
      children={messageOf(error)}
      onRetry={onRetry}
    />
  );
}

// The notice of the desktop shell, asked again on a timer and when the window comes back.
function useShellNotice(fast: boolean) {
  const query = useQuery({
    queryKey: ['desktop', 'update-notice'],
    queryFn: updateNotice,
    enabled: canAnnounceUpdates(),
    refetchInterval: fast ? INSTALL_WATCH_MS : REFRESH_MS,
    retry: false,
  });
  const { refetch, error } = query;
  useEffect(() => {
    if (error !== null) console.error(error);
  }, [error]);
  useEffect(() => {
    const onFocus = () => void refetch();
    const onVisible = () => {
      if (document.visibilityState === 'visible') void refetch();
    };
    window.addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      window.removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [refetch]);
  return query;
}

function ReleaseNotes({ notes }: { notes: string }) {
  if (notes.trim() === '') return <p className="muted">No release notes.</p>;
  return (
    <div className="update-notes">
      <MarkdownView source={notes} />
    </div>
  );
}

function AvailableDialog({
  note,
  installing,
  problem,
  newer,
  askError,
  onAskAgain,
  onInstall,
  onLater,
}: {
  note: UpdateNote;
  installing: boolean;
  problem: string | null;
  // The shell offers another update than the install named; a calm hint, not a failure.
  newer: string | null;
  askError: unknown;
  onAskAgain: () => void;
  onInstall: () => void;
  onLater: () => void;
}) {
  const titleId = useId();
  const problemRef = useRef<HTMLDivElement>(null);
  // the button that started the install was disabled and left the focus on the body
  useEffect(() => {
    if (problem !== null || newer !== null) problemRef.current?.focus();
  }, [problem, newer]);
  const later = installing ? () => undefined : onLater;
  return (
    <Dialog
      labelledBy={titleId}
      onEscape={later}
      onBackdrop={later}
      backdropPending={installing}
      onSubmit={(event: SubmitEvent<HTMLFormElement>) => {
        event.preventDefault();
        if (!installing) onInstall();
      }}
    >
      <h2 id={titleId}>NULLRADIX {note.version} is available</h2>
      <ReleaseNotes notes={note.notes} />
      {problem !== null && (
        <Alert
          ref={problemRef}
          tabIndex={-1}
          tone="danger"
          title="The update did not install"
          children={problem}
        />
      )}
      <div role="status" className="update-status">
        {newer !== null && (
          <Alert
            role="note"
            ref={problemRef}
            tabIndex={-1}
            tone="warning"
            title="A newer update is on offer"
            children={newer}
          />
        )}
        {askError !== null && <AskProblem error={askError} onRetry={onAskAgain} />}
      </div>
      <div className="actions">
        <Button type="submit" variant="primary" disabled={installing}>
          {installing ? 'Installing...' : 'Install now'}
        </Button>
        <Button type="button" autoFocus disabled={installing} onClick={later}>
          Later
        </Button>
      </div>
    </Dialog>
  );
}

function InstalledDialog({
  note,
  problem,
  askError,
  onAskAgain,
  onClose,
}: {
  note: UpdateNote;
  problem: string | null;
  askError: unknown;
  onAskAgain: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  return (
    <Dialog
      labelledBy={titleId}
      onEscape={onClose}
      onSubmit={(event: SubmitEvent<HTMLFormElement>) => {
        event.preventDefault();
        onClose();
      }}
    >
      <h2 id={titleId}>Updated to {note.version}</h2>
      <ReleaseNotes notes={note.notes} />
      {problem !== null && <Alert tone="danger" title="The note stays" children={problem} />}
      <div role="status" className="update-status">
        {askError !== null && <AskProblem error={askError} onRetry={onAskAgain} />}
      </div>
      <div className="actions">
        <Button type="submit" variant="primary" autoFocus>
          Close
        </Button>
      </div>
    </Dialog>
  );
}

// An install the page started; it counts as running once the shell has taken it.
interface Run {
  note: UpdateNote;
  accepted: boolean;
}

// Tells in the desktop app that an update is there or what the last one changed; nowhere else.
export function UpdateNotice() {
  const [run, setRun] = useState<Run | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  // the message of a refused install and the version its dialog showed then
  const [refused, setRefused] = useState<{ text: string; shown: string } | null>(null);
  const { data: notice, refetch, error: askError } = useShellNotice(run !== null);
  // the shell took the install and says it does not run: it stopped without a restart
  const stopped = run?.accepted === true && notice?.installing === false;
  const installing = run !== null && !stopped;
  const failure = stopped ? 'The tray menu of NULLRADIX names what went wrong.' : problem;

  async function install(note: UpdateNote) {
    setProblem(null);
    setRefused(null);
    setRun({ note, accepted: false });
    try {
      await installUpdate(note.version);
      // the answer that says "installing" comes before the page counts on it
      await refetch();
      setRun({ note, accepted: true });
    } catch (error) {
      setRun(null);
      if (error instanceof UpdateOfferChangedError) {
        // the dialog shows the newer update before anyone reads about it
        await refetch();
        setRefused({ text: messageOf(error), shown: note.version });
      } else {
        setProblem(messageOf(error));
      }
    }
  }

  function later(note: UpdateNote) {
    // an update the shell no longer offers has nothing to put off; the dialog only closes
    if (run !== null && notice?.available?.version !== note.version) {
      setProblem(null);
      setRefused(null);
      setRun(null);
      return;
    }
    void settle(() => dismissUpdate(note.version));
  }

  async function settle(call: () => Promise<void>) {
    setProblem(null);
    setRefused(null);
    try {
      await call();
      setRun(null);
    } catch (error) {
      setProblem(messageOf(error));
    }
    await refetch();
  }

  const askAgain = () => void refetch();
  const offered = run?.note ?? notice?.available ?? null;
  // under the title of the update the install named it would read like the wrong dialog
  const newer = refused !== null && offered?.version !== refused.shown ? refused.text : null;
  let dialog = null;
  if (offered !== null) {
    dialog = (
      <AvailableDialog
        note={offered}
        installing={installing}
        problem={failure}
        newer={newer}
        askError={askError}
        onAskAgain={askAgain}
        onInstall={() => void install(offered)}
        onLater={() => {
          later(offered);
        }}
      />
    );
  } else if (notice?.installed) {
    dialog = (
      <InstalledDialog
        note={notice.installed}
        problem={problem}
        askError={askError}
        onAskAgain={askAgain}
        onClose={() => void settle(dismissWhatsNew)}
      />
    );
  }
  if (!canAnnounceUpdates()) return null;
  return (
    <>
      {dialog}
      <div role="status" className="update-ask-problem">
        {dialog === null && askError !== null && <AskProblem error={askError} onRetry={askAgain} />}
      </div>
    </>
  );
}
