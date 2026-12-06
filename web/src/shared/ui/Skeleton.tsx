import type { CSSProperties, ReactNode } from 'react';
import './states.css';

type SkeletonProps =
  { variant: 'line'; width?: string } | { variant: 'card' } | { variant: 'block'; height?: string };

// A quiet placeholder; the container around it carries aria-busy and the text for readers.
export function Skeleton(props: SkeletonProps) {
  if (props.variant === 'card') {
    return (
      <div className="skeleton-card" aria-hidden="true" data-testid="skeleton-card">
        <span className="skeleton skeleton-line" style={{ width: '40%' }} />
        <span className="skeleton skeleton-line" style={{ width: '90%' }} />
        <span className="skeleton skeleton-line" style={{ width: '65%' }} />
        <span className="skeleton-chips">
          <span className="skeleton skeleton-chip" />
          <span className="skeleton skeleton-chip" />
        </span>
      </div>
    );
  }
  const style: CSSProperties =
    props.variant === 'line' ? { width: props.width } : { height: props.height ?? '96px' };
  return (
    <span
      className={`skeleton skeleton-${props.variant}`}
      style={style}
      aria-hidden="true"
      data-testid={`skeleton-${props.variant}`}
    />
  );
}

// Wraps skeletons: busy for assistive tech, with a hidden text naming what loads.
export function SkeletonGroup({
  label,
  className,
  style,
  children,
}: {
  label: string;
  className?: string;
  style?: CSSProperties;
  children: ReactNode;
}) {
  return (
    <div className={className} style={style} aria-busy="true">
      <span className="visually-hidden">{`Loading ${label}`}</span>
      {children}
    </div>
  );
}
