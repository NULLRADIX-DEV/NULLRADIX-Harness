import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { useNow } from '../../shared/lib/useNow';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { sessionQuery } from '../session/queries';
import { CheckSetting } from '../dispatcher/controls';
import { STEP_UP_CODE_LABEL, STEP_UP_LABEL } from './labels';
import { stepUpSettingQuery, useRedeemStepUp, useSetStepUp } from './queries';
import './stepUp.css';

export const STEP_UP_HOW =
  'Run nullradix confirm in a terminal and open the link it prints, or choose Confirm changes in the tray menu of the desktop app. Then save again.';

const TURN_OFF_HOW =
  'To turn the check off, run nullradix confirm --turn-off in a terminal and enter its code here. A confirmed session is not enough.';

const CODE_INVALID = 'The confirmation code is unknown or expired. Run nullradix confirm again.';

const TURN_OFF_CODE_INVALID =
  'The code is unknown, expired or no turn-off code. Run nullradix confirm --turn-off again.';

const MESSAGES = {
  'step-up-required': STEP_UP_HOW,
  'step-up-code-required': TURN_OFF_HOW,
  'command-change-needs-person': 'Only the person in the app can change this.',
  'step-up-code-invalid': TURN_OFF_CODE_INVALID,
};

const REDEEM_MESSAGES = {
  'step-up-code-invalid': CODE_INVALID,
};

function untilText(until: number): string {
  return new Date(until).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

// The field for a code from the terminal; Enter enters it and must not submit a form around it.
function CodeEntry({
  disabled,
  action,
  onEnter,
  onCancel,
}: {
  disabled: boolean;
  action: string;
  onEnter: (code: string, done: () => void) => void;
  onCancel?: () => void;
}) {
  const [code, setCode] = useState('');
  function submit() {
    const trimmed = code.trim();
    if (trimmed === '') return;
    onEnter(trimmed, () => {
      setCode('');
    });
  }
  return (
    <div className="step-up-code-row">
      <input
        aria-label={STEP_UP_CODE_LABEL}
        placeholder={STEP_UP_CODE_LABEL}
        className="mono"
        value={code}
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => {
          setCode(event.target.value);
        }}
        onKeyDown={(event) => {
          if (event.key !== 'Enter') return;
          event.preventDefault();
          submit();
        }}
      />
      <Button type="button" disabled={disabled || code.trim() === ''} onClick={submit}>
        {action}
      </Button>
      {onCancel && (
        <Button
          type="button"
          onClick={() => {
            setCode('');
            onCancel();
          }}
        >
          Cancel
        </Button>
      )}
    </div>
  );
}

// Whether this session is confirmed, and the way to confirm it with a code from the terminal.
export function StepUpConfirm() {
  const session = useQuery(sessionQuery());
  const redeem = useRedeemStepUp();
  const until = session.data?.elevatedUntil ?? null;
  const now = useNow(until !== null);
  const confirmed = until !== null && until > now;
  return (
    <div className="step-up-panel">
      {confirmed ? (
        <p>Confirmed until {untilText(until)}. Command fields may change.</p>
      ) : (
        <>
          <p className="muted">
            Not confirmed. {STEP_UP_HOW.replace(' Then save again.', '')} Or enter its code here.
          </p>
          <CodeEntry
            disabled={redeem.isPending}
            action="Confirm"
            onEnter={(code, done) => {
              redeem.mutate(code, { onSuccess: done });
            }}
          />
        </>
      )}
      <FormError message={problemMessage(redeem.error, REDEEM_MESSAGES, 'Could not confirm.')} />
    </div>
  );
}

// Confirmation state of this session and the switch for asking before commands change.
export function StepUpPanel() {
  const setting = useQuery(stepUpSettingQuery());
  const set = useSetStepUp();
  const [turningOff, setTurningOff] = useState(false);
  const required = setting.data?.required ?? true;

  return (
    <div className="step-up-panel">
      <CheckSetting
        label={STEP_UP_LABEL}
        hint="Fields that run commands (the Claude command, its arguments, permission mode, allowed tools, Git Bash path, worktree setup and the folder of an account outside the accounts folder) can only change after nullradix confirm."
        checked={required}
        disabled={setting.isPending || set.isPending}
        onChange={(checked) => {
          set.reset();
          if (checked) {
            setTurningOff(false);
            set.mutate({ required: true });
          } else {
            setTurningOff(true);
          }
        }}
      />
      {turningOff && <p className="muted">{TURN_OFF_HOW}</p>}
      <FormError message={problemMessage(set.error, MESSAGES, 'Could not change the setting.')} />
      {turningOff ? (
        <CodeEntry
          disabled={set.isPending}
          action="Turn off"
          onEnter={(code, done) => {
            set.mutate(
              { required: false, code },
              {
                onSuccess: () => {
                  done();
                  setTurningOff(false);
                },
              },
            );
          }}
          onCancel={() => {
            setTurningOff(false);
            set.reset();
          }}
        />
      ) : (
        <StepUpConfirm />
      )}
    </div>
  );
}
