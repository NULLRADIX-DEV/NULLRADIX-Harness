import { useId } from 'react';
import { Switch } from '../../shared/ui/Switch';
import { canSwitchAuto, type AutoLabels } from '../tickets/autoLabel';

export const NO_AUTO_LABELS_HINT =
  'Every ticket is Auto. Set an opt-in or opt-out label in the dispatcher settings to switch tickets to Manual.';

export const LABELS_FAILED_HINT =
  'Could not read the dispatcher labels, so the ticket cannot be switched.';

const SWITCH_HINT =
  'Auto: the dispatcher moves it along on its own. Manual: only a move by a person starts a run.';

// Auto or Manual: disabled until the labels are known, fixed to Auto when neither label is set.
export function AutoSwitch({
  on,
  opt,
  failed = false,
  busy = false,
  onChange,
}: {
  on: boolean;
  opt: AutoLabels | null;
  // the labels could not be read
  failed?: boolean;
  busy?: boolean;
  onChange: (on: boolean) => void;
}) {
  const hintId = useId();
  const fixed = opt !== null && !canSwitchAuto(opt);
  return (
    <div className="db-auto wide">
      <label className="option-row db-field-check">
        <Switch
          checked={fixed || on}
          disabled={opt === null || fixed}
          aria-disabled={busy || undefined}
          aria-describedby={hintId}
          onChange={(next) => {
            if (!busy) onChange(next);
          }}
        />
        <span>Auto</span>
      </label>
      <p className="db-auto-hint" id={hintId}>
        {fixed ? NO_AUTO_LABELS_HINT : failed ? LABELS_FAILED_HINT : SWITCH_HINT}
      </p>
    </div>
  );
}
