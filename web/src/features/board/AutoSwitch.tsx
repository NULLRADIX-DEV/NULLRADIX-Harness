import { useId } from 'react';
import { Switch } from '../../shared/ui/Switch';
import { canSwitchAuto, type AutoLabels } from '../tickets/autoLabel';

export const NO_AUTO_LABELS_HINT =
  'Every ticket is Auto. Set an opt-in or opt-out label in the dispatcher settings to switch tickets to Manual.';

const SWITCH_HINT =
  'Auto: the dispatcher moves it along on its own. Manual: only a move by a person starts a run.';

// Auto or Manual; fixed to Auto until the dispatcher labels are known and when none is set.
export function AutoSwitch({
  on,
  opt,
  busy = false,
  onChange,
}: {
  on: boolean;
  opt: AutoLabels | null;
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
        {fixed ? NO_AUTO_LABELS_HINT : SWITCH_HINT}
      </p>
    </div>
  );
}
