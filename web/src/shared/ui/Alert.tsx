import type { ReactNode } from 'react';
import { Button } from './Button';
import './states.css';

export function Alert({
  tone,
  title,
  children,
  onRetry,
}: {
  tone: 'info' | 'warning' | 'danger';
  title: string;
  children?: ReactNode;
  onRetry?: () => void;
}) {
  return (
    <div className={`alert alert-${tone}`} role={tone === 'danger' ? 'alert' : 'status'}>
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
