import { useState } from 'react';
import { isVersionConflict } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Alert } from '../../shared/ui/Alert';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FormError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { Progress } from '../../shared/ui/Progress';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { FormDialog } from '../settings/FormDialog';
import {
  BUDGET_CONFLICT,
  BUDGET_MESSAGES,
  CreateBudgetDialog,
  EditBudgetDialog,
} from './BudgetDialog';
import {
  PERIOD_NAME,
  PERIOD_WHEN,
  formatMoment,
  runsStartAgain,
  scopeName,
  scopeTitle,
  spentOf,
} from './budgetFormat';
import {
  useBudgets,
  useDeleteBudget,
  useReleaseBudget,
  type Budget,
  type BudgetState,
} from './budgetQueries';
import './budgets.css';

const TONES: Record<BudgetState, BadgeTone> = {
  ok: 'ok',
  warning: 'waiting',
  reached: 'danger',
  released: 'accent',
};

function stateLabel(budget: Budget): string {
  switch (budget.standing.state) {
    case 'ok':
      return 'OK';
    case 'warning':
      return '80 % reached';
    case 'reached':
      return 'Reached';
    case 'released':
      return `Released until ${formatMoment(budget.releasedUntil ?? budget.standing.periodEndsAt)}`;
  }
}

function Meter({ budget }: { budget: Budget }) {
  const { percent, state } = budget.standing;
  const shown = Math.min(percent, 100);
  const label = `${PERIOD_NAME[budget.period]} budget of ${scopeName(budget)}`;
  return (
    <Progress done={shown} total={100} label={label} caption="of the limit">
      <span className="budget-meter">
        <span
          className={`budget-bar is-${state}`}
          role="progressbar"
          aria-label={label}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={shown}
          aria-valuetext={`${String(percent)} %`}
        >
          <span style={{ width: `${String(shown)}%` }} />
        </span>
        <span className="budget-percent mono">{`${String(percent)} %`}</span>
      </span>
    </Progress>
  );
}

function Conflict({ onLoad }: { onLoad: () => void }) {
  return (
    <ConflictChoice
      label="Save conflict"
      message={BUDGET_CONFLICT}
      reloadLabel="Load current"
      busy={false}
      loaded
      autoFocus
      onReload={onLoad}
    />
  );
}

function DeleteDialog({ budget, onClose }: { budget: Budget; onClose: () => void }) {
  const remove = useDeleteBudget();
  const name = `${PERIOD_NAME[budget.period].toLowerCase()} budget of ${scopeName(budget)}`;
  return (
    <FormDialog
      title={`Delete ${name}`}
      hint="The budget stops counting. The runs it counted stay."
      submitLabel="Delete"
      danger
      ready
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate({ id: budget.id, version: budget.version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      {isVersionConflict(remove.error) ? (
        <Conflict
          onLoad={() => {
            remove.reset();
            onClose();
          }}
        />
      ) : (
        <FormError
          message={problemMessage(remove.error, BUDGET_MESSAGES, 'Could not delete the budget.')}
        />
      )}
    </FormDialog>
  );
}

function ReleaseDialog({ budget, onClose }: { budget: Budget; onClose: () => void }) {
  const release = useReleaseBudget();
  const name = `${PERIOD_NAME[budget.period].toLowerCase()} budget of ${scopeName(budget)}`;
  return (
    <FormDialog
      title={`Release ${name}`}
      hint={runsStartAgain(budget.period)}
      submitLabel="Release"
      ready
      pending={release.isPending}
      onSubmit={() => {
        release.mutate({ id: budget.id, version: budget.version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      {isVersionConflict(release.error) ? (
        <Conflict
          onLoad={() => {
            release.reset();
            onClose();
          }}
        />
      ) : (
        <FormError
          message={problemMessage(release.error, BUDGET_MESSAGES, 'Could not release the budget.')}
        />
      )}
    </FormDialog>
  );
}

function BudgetRow({
  budget,
  onOpen,
}: {
  budget: Budget;
  onOpen: (mode: 'edit' | 'delete' | 'release') => void;
}) {
  const name = `${PERIOD_NAME[budget.period].toLowerCase()} budget of ${scopeName(budget)}`;
  return (
    <li className="budget-row">
      <div className="budget-head">
        <strong className="budget-scope">{scopeTitle(budget)}</strong>
        <span className="muted">{PERIOD_WHEN[budget.period]}</span>
        <Badge tone={TONES[budget.standing.state]}>{stateLabel(budget)}</Badge>
      </div>
      <Meter budget={budget} />
      <p className="budget-facts muted">
        {spentOf(budget).map((text) => (
          <span key={text}>{text}</span>
        ))}
        <span>{`Resets ${formatMoment(budget.standing.periodEndsAt)}`}</span>
      </p>
      <span className="budget-actions">
        {budget.standing.state === 'reached' && (
          <Button
            variant="primary"
            className="small"
            aria-haspopup="dialog"
            aria-label={`Release the ${name}`}
            onClick={() => {
              onOpen('release');
            }}
          >
            Release
          </Button>
        )}
        <IconButton
          icon="edit"
          variant="ghost"
          aria-haspopup="dialog"
          label={`Edit the ${name}`}
          onClick={() => {
            onOpen('edit');
          }}
        />
        <IconButton
          icon="remove"
          variant="ghost"
          aria-haspopup="dialog"
          label={`Delete the ${name}`}
          onClick={() => {
            onOpen('delete');
          }}
        />
      </span>
    </li>
  );
}

type Open = { mode: 'create' } | { mode: 'edit' | 'delete' | 'release'; budget: Budget };

// What each budget has spent in its period, and the ways to change it.
export function BudgetsPanel() {
  const budgets = useBudgets();
  const [open, setOpen] = useState<Open | null>(null);
  const close = () => {
    setOpen(null);
  };

  let body;
  if (budgets.status === 'pending') {
    body = (
      <SkeletonGroup label="budgets" className="skeleton-stack">
        <Skeleton variant="block" height="72px" />
      </SkeletonGroup>
    );
  } else if (budgets.status === 'error') {
    body = (
      <Alert
        tone="danger"
        title={
          problemMessage(budgets.error, {}, 'Could not load the budgets.') ?? 'Could not load.'
        }
        onRetry={() => {
          void budgets.refetch();
        }}
      />
    );
  } else if (budgets.data.length === 0) {
    body = (
      <EmptyState
        title="No budgets"
        hint="A budget warns at 80 % and holds new runs at 100 % until you release or raise it."
      />
    );
  } else {
    body = (
      <ul className="budget-list" aria-label="Budgets">
        {budgets.data.map((budget) => (
          <BudgetRow
            key={budget.id}
            budget={budget}
            onOpen={(mode) => {
              setOpen({ mode, budget });
            }}
          />
        ))}
      </ul>
    );
  }

  return (
    <section className="budgets" aria-labelledby="budgets-title">
      <div className="budgets-head">
        <h2 id="budgets-title">Budgets</h2>
        <Button
          variant="primary"
          className="small"
          aria-haspopup="dialog"
          onClick={() => {
            setOpen({ mode: 'create' });
          }}
        >
          Add budget
        </Button>
      </div>
      {body}
      {open?.mode === 'create' && <CreateBudgetDialog onClose={close} />}
      {open?.mode === 'edit' && (
        <EditBudgetDialog
          budget={open.budget}
          latest={budgets.data?.find((budget) => budget.id === open.budget.id)}
          onClose={close}
        />
      )}
      {open?.mode === 'delete' && <DeleteDialog budget={open.budget} onClose={close} />}
      {open?.mode === 'release' && <ReleaseDialog budget={open.budget} onClose={close} />}
    </section>
  );
}
