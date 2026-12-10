import type { ReactNode } from 'react';
import type { ProblemFix } from '../api/problemFixes';
import { Button } from './Button';
import { LinkButton } from './LinkButton';
import './states.css';

export function Alert({
  tone,
  title,
  children,
  onRetry,
  fix,
  id,
  role,
}: {
  tone: 'info' | 'warning' | 'danger';
  title: string;
  children?: ReactNode;
  onRetry?: () => void;
  // The way to fix a known problem, shown before Try again.
  fix?: ProblemFix | null | undefined;
  id?: string;
  // Static text that must not be announced on its own: pass `note`.
  role?: 'alert' | 'status' | 'note';
}) {
  return (
    <div
      id={id}
      className={`alert alert-${tone}`}
      role={role ?? (tone === 'danger' ? 'alert' : 'status')}
    >
      <div className="alert-body">
        <p className="alert-title">{title}</p>
        {children && <div className="alert-text">{children}</div>}
      </div>
      {fix && <LinkButton to={fix.to}>{fix.label}</LinkButton>}
      {onRetry && (
        <Button onClick={onRetry} variant="secondary">
          Try again
        </Button>
      )}
    </div>
  );
}
