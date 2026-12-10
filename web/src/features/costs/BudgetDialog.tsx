import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { isVersionConflict } from '../../shared/api/errors';
import { fieldErrors, hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { problemMessage } from '../../shared/api/problemMessage';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { Select } from '../../shared/ui/Select';
import { accountsQuery } from '../accounts/queries';
import { projectsQuery } from '../projects/queries';
import { FormDialog } from '../settings/FormDialog';
import { useOpenedItem } from '../settings/openedItem';
import { PERIOD_NAME, scopeName } from './budgetFormat';
import { tokensText, typedTokens, typedUsd, usdText, valueOf, type Typed } from './budgetForm';
import {
  useCreateBudget,
  useUpdateBudget,
  type Budget,
  type BudgetPeriod,
  type BudgetScope,
  type CreateBudgetInput,
} from './budgetQueries';
import './budgets.css';

export const BUDGET_MESSAGES = {
  'budget-not-found': 'This budget no longer exists.',
  'budget-not-reached': 'This budget is not at its limit any more.',
  'budget-too-many': 'At most 100 budgets are kept. Delete one first.',
};

export const BUDGET_CONFLICT = 'This budget changed in the meantime.';
const GONE = BUDGET_MESSAGES['budget-not-found'];
const LIMITS_HINT = 'Set a dollar limit, a token limit or both. Cache reads are not counted.';
const FIELDS = ['scope', 'projectId', 'accountId', 'period', 'limitUsd', 'limitTokens'];

const SCOPES: { value: BudgetScope; label: string }[] = [
  { value: 'all', label: 'All runs' },
  { value: 'project', label: 'Project' },
  { value: 'account', label: 'Account' },
];

const PERIODS: { value: BudgetPeriod; label: string }[] = [
  { value: 'day', label: 'Day' },
  { value: 'month', label: 'Month' },
];

function isScope(value: string): value is BudgetScope {
  return SCOPES.some((scope) => scope.value === value);
}

function isPeriod(value: string): value is BudgetPeriod {
  return PERIODS.some((period) => period.value === value);
}

function aria(errorId: string, field: string, message: string | undefined) {
  return message === undefined
    ? {}
    : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-${field}` };
}

function badMessage(typed: Typed): string | undefined {
  return typed.kind === 'bad' ? typed.message : undefined;
}

interface LimitDraft {
  usd: string;
  tokens: string;
}

// The two limit fields, shown by the create and the edit form.
function LimitFields({
  draft,
  problems,
  errorId,
  onChange,
}: {
  draft: LimitDraft;
  problems: Readonly<Record<string, string>>;
  errorId: string;
  onChange: (change: Partial<LimitDraft>) => void;
}) {
  const usdId = useId();
  const tokensId = useId();
  const usdProblem = badMessage(typedUsd(draft.usd)) ?? problems['limitUsd'];
  const tokensProblem = badMessage(typedTokens(draft.tokens)) ?? problems['limitTokens'];
  return (
    <>
      <div className="budget-fields">
        <div>
          <label className="field">
            <span id={usdId}>Dollar limit (USD)</span>
            <input
              aria-labelledby={usdId}
              inputMode="decimal"
              autoComplete="off"
              placeholder="none"
              value={draft.usd}
              {...aria(errorId, 'limitUsd', usdProblem)}
              onChange={(event) => {
                onChange({ usd: event.target.value });
              }}
            />
          </label>
          <FieldError id={`${errorId}-limitUsd`} message={usdProblem} />
        </div>
        <div>
          <label className="field">
            <span id={tokensId}>Token limit</span>
            <input
              aria-labelledby={tokensId}
              inputMode="numeric"
              autoComplete="off"
              placeholder="none"
              value={draft.tokens}
              {...aria(errorId, 'limitTokens', tokensProblem)}
              onChange={(event) => {
                onChange({ tokens: event.target.value });
              }}
            />
          </label>
          <FieldError id={`${errorId}-limitTokens`} message={tokensProblem} />
        </div>
      </div>
      <p className="muted budget-hint">{LIMITS_HINT}</p>
    </>
  );
}

function limitsReady(draft: LimitDraft): boolean {
  const usd = typedUsd(draft.usd);
  const tokens = typedTokens(draft.tokens);
  return (
    usd.kind !== 'bad' && tokens.kind !== 'bad' && (usd.kind === 'value' || tokens.kind === 'value')
  );
}

export function CreateBudgetDialog({ onClose }: { onClose: () => void }) {
  const [scope, setScope] = useState<BudgetScope>('all');
  const [period, setPeriod] = useState<BudgetPeriod>('day');
  const [projectId, setProjectId] = useState('');
  const [accountId, setAccountId] = useState('');
  const [limits, setLimits] = useState<LimitDraft>({ usd: '', tokens: '' });
  const create = useCreateBudget();
  const projects = useQuery(projectsQuery());
  const accounts = useQuery(accountsQuery());
  const errorId = useId();
  const scopeId = useId();
  const projectLabel = useId();
  const accountLabel = useId();
  const periodId = useId();
  const problems = fieldErrors(create.error);
  const projectOptions = (projects.data ?? []).map((project) => ({
    value: project.id,
    label: `${project.key} - ${project.name}`,
  }));
  const accountOptions = (accounts.data?.items ?? []).map((account) => ({
    value: account.id,
    label: account.name,
  }));
  const target = scope === 'project' ? projectId : scope === 'account' ? accountId : 'none';

  function submit() {
    const usd = valueOf(typedUsd(limits.usd));
    const tokens = valueOf(typedTokens(limits.tokens));
    const body: CreateBudgetInput = {
      scope,
      period,
      ...(scope === 'project' ? { projectId } : {}),
      ...(scope === 'account' ? { accountId } : {}),
      ...(usd === null ? {} : { limitUsd: usd }),
      ...(tokens === null ? {} : { limitTokens: tokens }),
    };
    create.mutate(body, { onSuccess: onClose });
  }

  return (
    <FormDialog
      title="Add budget"
      submitLabel="Add budget"
      ready={target !== '' && limitsReady(limits)}
      pending={create.isPending}
      dirty={scope !== 'all' || period !== 'day' || limits.usd !== '' || limits.tokens !== ''}
      onSubmit={submit}
      onClose={onClose}
    >
      <div className="budget-fields">
        <div>
          <label className="field">
            <span id={scopeId}>Counts</span>
            <Select
              aria-labelledby={scopeId}
              value={scope}
              options={SCOPES}
              {...aria(errorId, 'scope', problems['scope'])}
              onChange={(value) => {
                if (isScope(value)) setScope(value);
              }}
            />
          </label>
          <FieldError id={`${errorId}-scope`} message={problems['scope']} />
        </div>
        <div>
          <label className="field">
            <span id={periodId}>Period</span>
            <Select
              aria-labelledby={periodId}
              value={period}
              options={PERIODS}
              {...aria(errorId, 'period', problems['period'])}
              onChange={(value) => {
                if (isPeriod(value)) setPeriod(value);
              }}
            />
          </label>
          <FieldError id={`${errorId}-period`} message={problems['period']} />
        </div>
      </div>
      {scope === 'project' && (
        <div>
          <label className="field">
            <span id={projectLabel}>Project</span>
            <Select
              aria-labelledby={projectLabel}
              value={projectId}
              options={projectOptions}
              placeholder="Choose a project"
              {...aria(errorId, 'projectId', problems['projectId'])}
              onChange={setProjectId}
            />
          </label>
          <FieldError id={`${errorId}-projectId`} message={problems['projectId']} />
        </div>
      )}
      {scope === 'account' && (
        <div>
          <label className="field">
            <span id={accountLabel}>Account</span>
            <Select
              aria-labelledby={accountLabel}
              value={accountId}
              options={accountOptions}
              placeholder="Choose an account"
              {...aria(errorId, 'accountId', problems['accountId'])}
              onChange={setAccountId}
            />
          </label>
          <FieldError id={`${errorId}-accountId`} message={problems['accountId']} />
        </div>
      )}
      <LimitFields
        draft={limits}
        problems={problems}
        errorId={errorId}
        onChange={(change) => {
          setLimits((previous) => ({ ...previous, ...change }));
        }}
      />
      <FormError
        message={
          hasUnplacedProblem(create.error, FIELDS)
            ? problemMessage(create.error, BUDGET_MESSAGES, 'Could not add the budget.')
            : null
        }
      />
    </FormDialog>
  );
}

function limitsOf(budget: Budget): LimitDraft {
  return { usd: usdText(budget.limitUsd), tokens: tokensText(budget.limitTokens) };
}

// Changed limits: an emptied field is null, an untouched one is left out.
function changesOf(draft: LimitDraft, base: Budget) {
  const usd = valueOf(typedUsd(draft.usd));
  const tokens = valueOf(typedTokens(draft.tokens));
  return {
    ...(usd === (base.limitUsd ?? null) ? {} : { limitUsd: usd }),
    ...(tokens === (base.limitTokens ?? null) ? {} : { limitTokens: tokens }),
  };
}

// Only the limits change; scope and period stay.
export function EditBudgetDialog({
  budget,
  latest,
  onClose,
}: {
  budget: Budget;
  // the budget as the list has it now, missing once it is gone
  latest: Budget | undefined;
  onClose: () => void;
}) {
  const [opened, rebase] = useOpenedItem(latest ?? budget);
  const [draft, setDraft] = useState(() => limitsOf(budget));
  const update = useUpdateBudget();
  const errorId = useId();
  const gone = latest === undefined;
  const changed = Object.keys(changesOf(draft, opened)).length > 0;
  const shown = limitsOf(opened);
  const problems = fieldErrors(update.error);

  function submit(from: Budget, version: number) {
    update.mutate({ id: from.id, version, ...changesOf(draft, from) }, { onSuccess: onClose });
  }

  return (
    <FormDialog
      title={`Edit ${PERIOD_NAME[budget.period].toLowerCase()} budget of ${scopeName(budget)}`}
      submitLabel="Save"
      ready={limitsReady(draft) && changed && !gone}
      pending={update.isPending}
      dirty={draft.usd !== shown.usd || draft.tokens !== shown.tokens}
      onSubmit={() => {
        submit(opened, opened.version);
      }}
      onClose={onClose}
    >
      <LimitFields
        draft={draft}
        problems={problems}
        errorId={errorId}
        onChange={(change) => {
          setDraft((previous) => ({ ...previous, ...change }));
        }}
      />
      {gone && <FormError message={GONE} />}
      {isVersionConflict(update.error) ? (
        <ConflictChoice
          label="Save conflict"
          message={BUDGET_CONFLICT}
          reloadLabel="Load current"
          busy={update.isPending}
          loaded={latest !== undefined && latest.version !== opened.version}
          autoFocus
          onReload={() => {
            update.reset();
            rebase();
            if (latest !== undefined) setDraft(limitsOf(latest));
          }}
          onKeep={() => {
            if (latest === undefined) return;
            const mine = opened;
            rebase();
            submit(mine, latest.version);
          }}
        />
      ) : (
        <FormError
          message={
            hasUnplacedProblem(update.error, FIELDS)
              ? problemMessage(update.error, BUDGET_MESSAGES, 'Could not save the budget.')
              : null
          }
        />
      )}
    </FormDialog>
  );
}
