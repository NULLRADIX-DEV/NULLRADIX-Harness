import { useEffect, useRef, useState, type ReactNode } from 'react';
import { fieldErrors } from '../../shared/api/fieldErrors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { SettingRow, labelIdOf } from '../settings/SettingRow';
import { STEP_UP_HOW, StepUpConfirm } from '../stepUp/StepUpPanel';
import { askedForConfirmation, useConfirmation } from '../stepUp/useConfirmation';
import { CHANNEL_TEXT } from './labels';
import { useClearChannelSecret, useSetChannelSecret, type SecretChannel } from './queries';

const MESSAGES = {
  'step-up-required': STEP_UP_HOW,
  'version-conflict': 'The notification settings changed in the meantime. Try again.',
  'secret-vault-changed': 'The secrets were reset in the meantime. Enter the value again.',
  'secret-store-failed': 'The system secret store did not answer. Try again in a moment.',
  'secret-key-missing':
    'The stored secrets cannot be opened on this machine. The Accounts section says what to do.',
  'secret-key-wrong':
    'The stored secrets cannot be opened on this machine. The Accounts section says what to do.',
  'secret-vault-missing':
    'The stored secrets cannot be opened on this machine. The Accounts section says what to do.',
};

type Action = 'save' | 'remove';

// What the person asks for next to the field after a refusal that needs a confirmed session.
const WAITING_TEXT: Readonly<Record<Action, string>> = {
  save: 'Saving a secret needs a confirmed session. It is saved as soon as you confirm.',
  remove: 'Removing a secret needs a confirmed session. It is removed as soon as you confirm.',
};

const FALLBACK: Readonly<Record<Action, string>> = {
  save: 'Could not save the secret.',
  remove: 'Could not remove the secret.',
};

interface SecretFieldProps {
  channel: SecretChannel;
  label: string;
  // names the secret in the question before it is removed, such as "access token"
  noun: string;
  hint: ReactNode;
  placeholder: string;
  // a secret is stored; only that is known, never the secret
  stored: boolean;
  disabled: boolean;
}

// A write-only secret: it is sent and forgotten, and only whether one is stored shows.
export function SecretField({
  channel,
  label,
  noun,
  hint,
  placeholder,
  stored,
  disabled,
}: SecretFieldProps) {
  const set = useSetChannelSecret();
  const clear = useClearChannelSecret();
  const { confirmed } = useConfirmation();
  const [value, setValue] = useState('');
  const [editing, setEditing] = useState(false);
  const [removing, setRemoving] = useState(false);
  // where the focus goes when the control it was on is replaced
  const [focus, setFocus] = useState<'replace' | 'remove' | 'input' | null>(null);
  const [problem, setProblem] = useState<unknown>(null);
  const [action, setAction] = useState<Action>('save');
  const [waiting, setWaiting] = useState(false);
  // the call to repeat once the session is confirmed; it holds the entry until then
  const again = useRef<(() => void) | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const confirmation = useRef<HTMLDivElement>(null);
  const state = useRef<HTMLDivElement>(null);
  const locked = disabled || set.isPending || clear.isPending || waiting;

  // the code field is the next thing to use, so the focus goes there when the question starts
  useEffect(() => {
    if (waiting) confirmation.current?.querySelector('input')?.focus();
  }, [waiting]);

  // the control was locked while the call ran, so after a plain refusal it takes the focus back
  useEffect(() => {
    if (problem === null || locked) return;
    if (action === 'save') input.current?.focus();
    else state.current?.querySelector<HTMLElement>('[data-remove]')?.focus();
  }, [problem, locked, action]);

  function attempt(what: Action, send: () => Promise<void>, retried: boolean) {
    setAction(what);
    setProblem(null);
    setWaiting(false);
    send().then(
      () => {
        again.current = null;
        setEditing(false);
        setRemoving(false);
        setFocus(what === 'save' ? 'replace' : 'input');
      },
      (error: unknown) => {
        if (askedForConfirmation(error) && !retried) {
          again.current = () => {
            attempt(what, send, true);
          };
          setWaiting(true);
        } else {
          again.current = null;
          if (what === 'remove') setRemoving(false);
        }
        setProblem(error);
      },
    );
  }

  // one retry once the session is confirmed, however the person confirmed it
  useEffect(() => {
    if (!waiting || !confirmed) return;
    const retry = again.current;
    again.current = null;
    retry?.();
  }, [waiting, confirmed]);

  function save() {
    const secret = value.trim();
    if (secret === '') return;
    setValue('');
    setFocus(null);
    attempt(
      'save',
      async () => {
        try {
          await set.mutateAsync({ channel, value: secret });
        } finally {
          // the cache keeps no copy of the secret
          set.reset();
        }
      },
      false,
    );
  }

  function remove() {
    setFocus(null);
    attempt(
      'remove',
      async () => {
        try {
          await clear.mutateAsync(channel);
        } finally {
          clear.reset();
        }
      },
      false,
    );
  }

  function cancelWaiting() {
    again.current = null;
    setWaiting(false);
    setProblem(null);
  }

  function cancelEdit() {
    setValue('');
    cancelWaiting();
    setEditing(false);
    setFocus('replace');
  }

  const showInput = !stored || editing;
  const field = fieldErrors(problem)['value'];
  // the confirmation panel says a refusal that asks for a confirmed session
  const message =
    problem === null || (waiting && askedForConfirmation(problem))
      ? null
      : (field ?? problemMessage(problem, MESSAGES, FALLBACK[action]));

  return (
    <>
      <SettingRow label={label} hint={hint} error={message}>
        {(control) =>
          showInput ? (
            <>
              <input
                {...control}
                ref={input}
                type="password"
                autoComplete="off"
                spellCheck={false}
                placeholder={placeholder}
                value={value}
                disabled={locked}
                autoFocus={editing || focus === 'input'}
                onChange={(event) => {
                  setValue(event.target.value);
                }}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') {
                    event.preventDefault();
                    save();
                  } else if (event.key === 'Escape' && stored) {
                    cancelEdit();
                  }
                }}
              />
              <Button variant="primary" disabled={locked || value.trim() === ''} onClick={save}>
                {CHANNEL_TEXT.save}
              </Button>
              {stored && (
                <Button disabled={disabled || set.isPending} onClick={cancelEdit}>
                  {CHANNEL_TEXT.cancel}
                </Button>
              )}
            </>
          ) : (
            <div
              ref={state}
              role="group"
              className="secret-state"
              id={control.id}
              aria-labelledby={labelIdOf(control.id)}
              aria-describedby={control['aria-describedby']}
            >
              {removing ? (
                <>
                  <span>Remove the {noun}?</span>
                  <Button variant="danger" disabled={locked} onClick={remove}>
                    {CHANNEL_TEXT.remove}
                  </Button>
                  <Button
                    autoFocus
                    disabled={clear.isPending}
                    onClick={() => {
                      cancelWaiting();
                      setRemoving(false);
                      setFocus('remove');
                    }}
                  >
                    Keep
                  </Button>
                </>
              ) : (
                <>
                  <Badge tone="ok">{CHANNEL_TEXT.saved}</Badge>
                  <Button
                    autoFocus={focus === 'replace'}
                    disabled={locked}
                    onClick={() => {
                      setProblem(null);
                      setEditing(true);
                    }}
                  >
                    {CHANNEL_TEXT.replace}
                  </Button>
                  <Button
                    data-remove
                    autoFocus={focus === 'remove'}
                    disabled={locked}
                    onClick={() => {
                      setProblem(null);
                      setRemoving(true);
                    }}
                  >
                    {CHANNEL_TEXT.remove}
                  </Button>
                </>
              )}
            </div>
          )
        }
      </SettingRow>
      {waiting && (
        <div className="secret-confirm" ref={confirmation}>
          <p className="setting-hint" role="status">
            {WAITING_TEXT[action]}
          </p>
          <StepUpConfirm />
          <Button onClick={cancelWaiting}>{CHANNEL_TEXT.cancel}</Button>
        </div>
      )}
    </>
  );
}
