import type { ReactNode } from 'react';
import { Button } from './Button';
import './states.css';

export function Alert({
  tone,
  title,
  children,
  onRetry,
  id,
  role,
}: {
  tone: 'info' | 'warning' | 'danger';
  title: string;
  children?: ReactNode;
  onRetry?: () => void;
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
      {onRetry && (
        <Button onClick={onRetry} variant="secondary">
          Try again
        </Button>
      )}
    </div>
  );
}
