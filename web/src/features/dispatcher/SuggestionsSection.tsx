import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import {
  suggestionsQuery,
  useApplySuggestion,
  useDismissSuggestion,
  type PatchOp,
  type Suggestion,
} from './overviewQueries';

const FIELD_LABELS: Record<string, string> = {
  maxTurns: 'turns',
  timeoutMinutes: 'time limit (min)',
};

// A change in the words of the interface, such as `small: turns 40 -> 60`.
export function describeOp(op: PatchOp): string {
  const [head = '', place = '', field = ''] = op.path.split('.');
  const label =
    head === 'profiles'
      ? `${place}: ${FIELD_LABELS[field] ?? field}`
      : head === 'rules'
        ? `rule ${String(Number(place) + 1)}: profile`
        : 'default profile';
  return `${label} ${String(op.from)} -> ${String(op.to)}`;
}

const count = (n: number, one: string, many: string) => `${String(n)} ${n === 1 ? one : many}`;

const STALE_CODES = [
  'suggestion-config-changed',
  'suggestion-not-found',
  'version-conflict',
] as const;
type StaleCode = (typeof STALE_CODES)[number];

// Codes after which the list is stale; the fresh one comes with the notice.
const STALE_MESSAGES: Readonly<Record<StaleCode, string>> = {
  'suggestion-config-changed':
    'The configuration changed meanwhile; the suggestions were worked out again.',
  'suggestion-not-found': 'This suggestion is gone; the list was worked out again.',
  'version-conflict':
    'Someone saved the configuration meanwhile; the suggestions were worked out again.',
};

function staleMessage(error: unknown): string | null {
  if (!(error instanceof ApiProblemError)) return null;
  const code = STALE_CODES.find((stale) => stale === error.code);
  return code === undefined ? null : STALE_MESSAGES[code];
}

const MESSAGES = {
  ...STALE_MESSAGES,
  'step-up-required': 'Confirm the change first: run `nullradix confirm` and open the link.',
  'command-change-needs-person': 'Only a person may apply this change.',
  'suggestion-needs-person': 'Only the person in the app may hide or show suggestions.',
};

function SuggestionCard({
  suggestion,
  busy,
  dismissed,
  onApply,
  onDismiss,
}: {
  suggestion: Suggestion;
  busy: boolean;
  dismissed: boolean;
  onApply: () => void;
  onDismiss: (hidden: boolean) => void;
}) {
  const patch = suggestion.patch ?? null;
  return (
    <article
      className={`suggestion-card${patch === null ? ' hint' : ''}`}
      aria-label={suggestion.title}
    >
      <h4>{suggestion.title}</h4>
      <p className="muted">{suggestion.reason}</p>
      {patch !== null && (
        <ul className="suggestion-diff">
          {patch.map((op) => (
            <li key={op.path}>
              <code>{describeOp(op)}</code>
            </li>
          ))}
        </ul>
      )}
      <div className="actions">
        {dismissed ? (
          <Button
            disabled={busy}
            onClick={() => {
              onDismiss(false);
            }}
          >
            Show again
          </Button>
        ) : (
          <>
            {patch !== null && (
              <Button variant="primary" disabled={busy} onClick={onApply}>
                Apply
              </Button>
            )}
            <Button
              disabled={busy}
              onClick={() => {
                onDismiss(true);
              }}
            >
              Hide
            </Button>
          </>
        )}
      </div>
    </article>
  );
}

// Suggestions for the dispatcher configuration from the runs: apply, hide, show again.
export function SuggestionsSection() {
  const list = useQuery(suggestionsQuery());
  const apply = useApplySuggestion();
  const dismiss = useDismissSuggestion();
  const [showDismissed, setShowDismissed] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const busy = apply.isPending || dismiss.isPending;
  const failure = apply.error ?? dismiss.error;
  const stale = staleMessage(failure);
  const data = list.data;
  const changes = data?.items.filter((s) => s.patch !== null && s.patch !== undefined) ?? [];
  const hints = data?.items.filter((s) => s.patch === null || s.patch === undefined) ?? [];

  function card(suggestion: Suggestion, dismissed = false) {
    return (
      <SuggestionCard
        key={suggestion.id}
        suggestion={suggestion}
        busy={busy}
        dismissed={dismissed}
        onApply={() => {
          if (!data) return;
          setNotice(null);
          dismiss.reset();
          apply.mutate(
            { id: suggestion.id, configHash: data.configHash },
            {
              onSuccess: () => {
                setNotice(`Applied: ${(suggestion.patch ?? []).map(describeOp).join(', ')}`);
              },
            },
          );
        }}
        onDismiss={(hidden) => {
          setNotice(null);
          apply.reset();
          dismiss.mutate({ id: suggestion.id, hidden });
        }}
      />
    );
  }

  return (
    <section className="dispatcher-suggestions" aria-labelledby="dispatcher-suggestions-title">
      <h3 id="dispatcher-suggestions-title">Suggestions</h3>
      {data && (
        <p className="muted">
          Based on {count(data.runs, 'run', 'runs')} in{' '}
          {count(data.projects, 'project', 'projects')} since{' '}
          {new Date(data.windowStartsAt).toLocaleDateString()}, each profile with its current
          limits.
        </p>
      )}
      {list.isPending && <p className="muted">Working out the suggestions...</p>}
      <FormError message={problemMessage(list.error, {}, 'The suggestions could not be loaded.')} />
      {stale !== null ? (
        <p className="suggestion-notice" role="status">
          {stale}
        </p>
      ) : (
        <FormError message={problemMessage(failure, MESSAGES, 'The suggestion failed.')} />
      )}
      {notice !== null && (
        <p className="suggestion-notice" role="status">
          {notice}
        </p>
      )}
      {data?.items.length === 0 && (
        <p className="muted">Nothing stands out; the dispatcher runs smoothly.</p>
      )}
      {changes.length > 0 && (
        <section aria-label="Changes">
          <h4 className="suggestion-group">Changes</h4>
          {changes.map((s) => card(s))}
        </section>
      )}
      {hints.length > 0 && (
        <section aria-label="Hints">
          <h4 className="suggestion-group">Hints</h4>
          {hints.map((s) => card(s))}
        </section>
      )}
      {data && (
        <div className="suggestion-foot muted">
          {data.insufficient.length > 0 && (
            <p>
              Too few runs:{' '}
              {data.insufficient
                .map((item) => `${item.profile} (${String(item.runs)}/${String(item.needed)})`)
                .join(', ')}
            </p>
          )}
          {data.dismissed.length > 0 && (
            <Button
              onClick={() => {
                setShowDismissed(!showDismissed);
              }}
            >
              {`${String(data.dismissed.length)} hidden - ${showDismissed ? 'hide them' : 'show them'}`}
            </Button>
          )}
          {showDismissed && data.dismissed.map((s) => card(s, true))}
        </div>
      )}
    </section>
  );
}
