import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { Alert } from '../../../shared/ui/Alert';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { FormError } from '../../../shared/ui/FormError';
import { Input } from '../../../shared/ui/Input';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { Tabs, type TabItem } from '../../../shared/ui/Tabs';
import { memoryProblem } from '../messages';
import type { Project } from '../../projects/queries';
import { contextQuery, useSetBudget, type ContextBudget, type ContextText } from './queries';
import './context.css';

type Start = 'session' | 'run';
const TABS: readonly TabItem<Start>[] = [
  { id: 'session', label: 'Session' },
  { id: 'run', label: 'Run' },
];
const NUMBER = new Intl.NumberFormat('en-US');

function BudgetRow({ project, budget }: { project: string; budget: ContextBudget }) {
  const inputId = useId();
  const helpId = useId();
  const rangeId = useId();
  const save = useSetBudget(project);
  const [draft, setDraft] = useState<string | null>(null);
  const shown = draft ?? String(budget.tokens);
  const tokens = Number(shown);
  const valid = Number.isInteger(tokens) && tokens >= budget.min && tokens <= budget.max;
  const changed = draft !== null && tokens !== budget.tokens;
  const invalid = draft !== null && !valid;

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!valid || save.isPending) return;
    save.mutate(
      { budget: tokens },
      {
        onSuccess: () => {
          setDraft(null);
        },
      },
    );
  }
  function reset() {
    save.mutate(
      { budget: null },
      {
        onSuccess: () => {
          setDraft(null);
        },
      },
    );
  }
  return (
    <form className="mem-budget" onSubmit={submit}>
      <label htmlFor={inputId}>Token budget for full entries</label>
      <div className="mem-budget-field">
        <Input
          id={inputId}
          type="number"
          value={shown}
          aria-describedby={invalid ? `${helpId} ${rangeId}` : helpId}
          {...(invalid ? { 'aria-invalid': true as const } : {})}
          onChange={setDraft}
        />
        <Button type="submit" variant="primary" disabled={!changed || !valid || save.isPending}>
          Save
        </Button>
        <Button type="button" disabled={!budget.custom || save.isPending} onClick={reset}>
          Use default
        </Button>
      </div>
      <p id={helpId} className="mem-budget-help">
        Always entries beyond it become one line; the default is {NUMBER.format(budget.default)}{' '}
        tokens. Agents read an entry in full with memory_get.
      </p>
      <p id={rangeId} className="mem-budget-help" role="status">
        {invalid
          ? `Between ${NUMBER.format(budget.min)} and ${NUMBER.format(budget.max)} tokens.`
          : ''}
      </p>
      <FormError message={memoryProblem(save.error, 'Could not save the budget.')} />
    </form>
  );
}

function Stats({ text, unit }: { text: ContextText; unit: string }) {
  return (
    <dl className="mem-ctx-stats">
      <div>
        <dt>Tokens</dt>
        <dd>~{NUMBER.format(text.tokens)}</dd>
      </div>
      <div>
        <dt>Size</dt>
        <dd>
          {NUMBER.format(text.size)} of {NUMBER.format(text.limit)} {unit}
        </dd>
      </div>
      <div>
        <dt>In full</dt>
        <dd>{text.full}</dd>
      </div>
      <div>
        <dt>As a line</dt>
        <dd>{text.lines}</dd>
      </div>
      {text.leftOut > 0 && (
        <div>
          <dt>Left out</dt>
          <dd>{text.leftOut}</dd>
        </div>
      )}
    </dl>
  );
}

function Largest({ text }: { text: ContextText }) {
  const headingId = useId();
  if (text.largest.length === 0) return null;
  return (
    <section aria-labelledby={headingId}>
      <h3 id={headingId} className="mem-ctx-sub">
        Largest parts
      </h3>
      <ol className="mem-ctx-largest">
        {text.largest.map((part) => (
          <li key={part.id}>
            <span className="mem-ctx-title">{part.title}</span>
            <Badge size="sm">{part.kind}</Badge>
            <span className="mem-ctx-form">{part.form === 'full' ? 'in full' : 'line'}</span>
            <span className="mem-ctx-tokens">~{NUMBER.format(part.tokens)}</span>
          </li>
        ))}
      </ol>
    </section>
  );
}

// What a session and a run of the project get from the memory, its size and the budget.
export function ContextPanel({ project }: { project: Project }) {
  const preview = useQuery(contextQuery(project.id));
  const [start, setStart] = useState<Start>('session');
  const textId = useId();
  if (preview.status === 'pending') {
    return (
      <SkeletonGroup label="context preview">
        <Skeleton variant="block" height="160px" />
      </SkeletonGroup>
    );
  }
  if (preview.status === 'error') {
    return (
      <Alert
        tone="danger"
        title="Could not load the context preview."
        onRetry={() => {
          void preview.refetch();
        }}
      />
    );
  }
  const data = preview.data;
  const text = start === 'session' ? data.session : data.run;
  return (
    <div className="mem-ctx">
      <p className="mem-ctx-intro">
        Exactly what a Claude Code session in {project.key} and a run on it get from the memory:
        General and the project, always entries in full, every other entry as one line. The Run
        preview is without board entries.
      </p>
      <BudgetRow
        key={`${String(data.budget.tokens)}-${String(data.budget.custom)}`}
        project={project.id}
        budget={data.budget}
      />
      <Tabs
        label="Start"
        tabs={TABS}
        value={start}
        onChange={setStart}
        panelClassName="mem-ctx-panel"
      >
        <Stats text={text} unit={start === 'session' ? 'units' : 'bytes'} />
        <Largest text={text} />
        <section aria-labelledby={textId}>
          <h3 id={textId} className="mem-ctx-sub">
            Text
          </h3>
          {text.text === '' ? (
            <p className="mem-ctx-empty">
              A run gets no Memory section: no entry reaches a prompt.
            </p>
          ) : (
            <pre
              className="mem-ctx-text"
              tabIndex={0}
              aria-label={start === 'session' ? 'Session text' : 'Run text'}
            >
              {text.text}
            </pre>
          )}
        </section>
      </Tabs>
      {start === 'session' && (
        <p className="mem-ctx-note">
          A real session start adds the code map hint (up to 700 units) below this text; its room is
          kept free.
        </p>
      )}
    </div>
  );
}
