import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { Alert } from './Alert';
import { EmptyState } from './EmptyState';
import { Skeleton, SkeletonGroup } from './Skeleton';
import { Spinner } from './Spinner';

describe('Skeleton', () => {
  it('hides every variant from assistive tech and applies width and height', () => {
    render(
      <>
        <Skeleton variant="line" width="40%" />
        <Skeleton variant="card" />
        <Skeleton variant="block" height="120px" />
      </>,
    );
    expect(screen.getByTestId('skeleton-line')).toHaveStyle({ width: '40%' });
    expect(screen.getByTestId('skeleton-block')).toHaveStyle({ height: '120px' });
    expect(screen.getByTestId('skeleton-card')).toHaveAttribute('aria-hidden', 'true');
    expect(screen.getByTestId('skeleton-line')).toHaveAttribute('aria-hidden', 'true');
  });

  it('marks the group busy and names what loads', () => {
    const { container } = render(
      <SkeletonGroup label="tickets">
        <Skeleton variant="card" />
      </SkeletonGroup>,
    );
    expect(container.firstElementChild).toHaveAttribute('aria-busy', 'true');
    expect(screen.getByText('Loading tickets')).toHaveClass('visually-hidden');
  });
});

describe('Spinner', () => {
  it('is a status with its label', () => {
    render(<Spinner label="Saving" />);
    expect(screen.getByRole('status')).toHaveTextContent('Saving');
  });
});

describe('EmptyState', () => {
  it('shows title, hint and action, and skips what is missing', () => {
    const { rerender } = render(
      <EmptyState title="No tickets" hint="Add one." action={<button type="button">Add</button>} />,
    );
    expect(screen.getByText('No tickets')).toBeInTheDocument();
    expect(screen.getByText('Add one.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Add' })).toBeInTheDocument();
    rerender(<EmptyState title="Empty" />);
    expect(screen.queryByRole('button')).toBeNull();
  });
});

describe('Alert', () => {
  it('uses role alert for danger and status otherwise', () => {
    const { rerender } = render(<Alert tone="danger" title="Failed" />);
    expect(screen.getByRole('alert')).toHaveTextContent('Failed');
    rerender(<Alert tone="warning" title="Careful" />);
    expect(screen.getByRole('status')).toHaveTextContent('Careful');
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('takes a role and an id of its own, such as a note nobody announces', () => {
    render(<Alert id="warn" role="note" tone="warning" title="Careful" />);
    const note = screen.getByRole('note');
    expect(note).toHaveAttribute('id', 'warn');
    expect(note).toHaveTextContent('Careful');
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('retries on the button', async () => {
    const onRetry = vi.fn();
    render(
      <Alert tone="danger" title="Could not load" onRetry={onRetry}>
        Offline
      </Alert>,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(onRetry).toHaveBeenCalledOnce();
    expect(screen.getByText('Offline')).toBeInTheDocument();
  });
});
