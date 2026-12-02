import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { Badge } from './Badge';

describe('Badge', () => {
  it('is neutral and medium by default', () => {
    render(<Badge>Plain</Badge>);
    expect(screen.getByText('Plain')).toHaveClass('badge');
    expect(screen.getByText('Plain').className).toBe('badge');
  });

  it('carries the tone, size and extra classes', () => {
    render(
      <Badge tone="waiting" size="sm" className="extra">
        Open
      </Badge>,
    );
    expect(screen.getByText('Open')).toHaveClass('badge', 'waiting', 'sm', 'extra');
  });
});
