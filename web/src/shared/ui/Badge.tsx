import type { ComponentProps } from 'react';
import './badge.css';

export type BadgeTone = 'neutral' | 'accent' | 'ok' | 'waiting' | 'blocked' | 'danger';
export type BadgeSize = 'sm' | 'md';

interface BadgeProps extends ComponentProps<'span'> {
  tone?: BadgeTone;
  size?: BadgeSize;
  as?: 'span' | 'strong';
}

export function Badge({
  tone = 'neutral',
  size = 'md',
  as: Tag = 'span',
  className,
  ...props
}: BadgeProps) {
  const classes = ['badge', tone === 'neutral' ? '' : tone, size === 'sm' ? 'sm' : '', className]
    .filter(Boolean)
    .join(' ');
  return <Tag {...props} className={classes} />;
}
