import { useId, type ReactNode } from 'react';
import './settings.css';

export interface RowControlProps {
  id: string;
  'aria-describedby': string | undefined;
}

interface SettingRowProps {
  label: string;
  hint?: ReactNode;
  error?: ReactNode;
  children: (control: RowControlProps) => ReactNode;
}

// One setting: label and short help on the left, the control on the right.
export function SettingRow({ label, hint, error, children }: SettingRowProps) {
  const id = useId();
  const hintId = hint ? `${id}-hint` : undefined;
  return (
    <div className="setting-row">
      <div className="setting-text">
        <label htmlFor={id}>{label}</label>
        {hint ? (
          <p className="setting-hint" id={hintId}>
            {hint}
          </p>
        ) : null}
        {error}
      </div>
      <div className="setting-control">{children({ id, 'aria-describedby': hintId })}</div>
    </div>
  );
}
