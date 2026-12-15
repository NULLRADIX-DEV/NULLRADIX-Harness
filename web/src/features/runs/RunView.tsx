import { useId, useState } from 'react';
import { useNow } from '../../shared/lib/useNow';
import { ChevronDownIcon } from '../../shared/ui/icons';
import { isActive, type Run } from './queries';
import { RunBody } from './RunBody';
import { RunHead } from './RunHead';

// One run as a disclosure: the head always, the body once opened.
export function RunView({
  run,
  defaultOpen = false,
  budgetMinutes = null,
}: {
  run: Run;
  defaultOpen?: boolean;
  // the budget of the estimate of the ticket, shown on a work run
  budgetMinutes?: number | null;
}) {
  const [open, setOpen] = useState(defaultOpen);
  const bodyId = useId();
  const now = useNow(isActive(run.status));
  return (
    <section className="run-card" aria-label={`Run ${run.label}`}>
      <button
        type="button"
        className="run-card-head"
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => {
          setOpen((current) => !current);
        }}
      >
        <span className="run-card-caret" data-open={open}>
          <ChevronDownIcon />
        </span>
        <RunHead run={run} now={now} budgetMinutes={budgetMinutes} />
      </button>
      <div id={bodyId} hidden={!open}>
        {open && <RunBody run={run} />}
      </div>
    </section>
  );
}
