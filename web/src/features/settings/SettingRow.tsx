import { useId, type ReactNode } from 'react';
import './settings.css';

export interface RowControlProps {
  id: string;
  'aria-describedby': string | undefined;
  'aria-invalid': true | undefined;
}

interface SettingRowProps {
  label: string;
  hint?: ReactNode;
  error?: string | null | undefined;
  // control under the text, over the full width
  wide?: boolean;
  children: (control: RowControlProps) => ReactNode;
}

// Id of the label of the control with `controlId`, for a popup of the control to name itself.
export function labelIdOf(controlId: string): string {
  return `${controlId}-label`;
}

// One setting: label and short help on the left, the control on the right.
export function SettingRow({ label, hint, error, wide, children }: SettingRowProps) {
  const id = useId();
  const hintId = hint ? `${id}-hint` : undefined;
  const errorId = error ? `${id}-error` : undefined;
  const described = [hintId, errorId].filter(Boolean).join(' ') || undefined;
  return (
    <div className={wide ? 'setting-row wide' : 'setting-row'}>
      <div className="setting-text">
        <div className="setting-title">
          <label className="setting-label" id={labelIdOf(id)} htmlFor={id}>
            {label}
          </label>
        </div>
        {hint ? (
          <p className="setting-hint" id={hintId}>
            {hint}
          </p>
        ) : null}
        {error ? (
          <p className="form-error" id={errorId} role="alert">
            {error}
          </p>
        ) : null}
      </div>
      <div className="setting-control">
        {children({ id, 'aria-describedby': described, 'aria-invalid': error ? true : undefined })}
      </div>
    </div>
  );
}
