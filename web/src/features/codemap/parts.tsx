import type { ReactNode } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { codeProblem } from './queries';

// Placeholders while a list loads.
export function ListSkeleton({ label }: { label: string }) {
  return (
    <SkeletonGroup label={label} className="skeleton-stack">
      <Skeleton variant="block" height="56px" />
      <Skeleton variant="block" height="56px" />
      <Skeleton variant="block" height="56px" />
    </SkeletonGroup>
  );
}

// A list that could not be read, with the way to read it again.
export function ListFailed({
  error,
  what,
  onRetry,
}: {
  error: unknown;
  what: string;
  onRetry: () => void;
}) {
  return (
    <Alert
      tone="danger"
      title={codeProblem(error, `Could not load ${what}.`) ?? ''}
      onRetry={onRetry}
    />
  );
}

// The kind of a symbol as a small label.
export function KindLabel({ children }: { children: ReactNode }) {
  return <span className="cm-kind">{children}</span>;
}

// A number with its noun: `1 file`, `2 files`.
export function count(amount: number, noun: string): string {
  return `${String(amount)} ${amount === 1 ? noun : `${noun}s`}`;
}
