import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Tooltip } from './Tooltip';

afterEach(() => {
  vi.useRealTimers();
});

describe('Tooltip', () => {
  it('shows on keyboard focus at once, links the trigger and hides on Escape', async () => {
    const user = userEvent.setup();
    render(
      <Tooltip label="Edit" shortcut="E">
        <button type="button">Trigger</button>
      </Tooltip>,
    );
    await user.tab();
    const tip = screen.getByRole('tooltip');
    expect(tip).toHaveTextContent('Edit');
    expect(tip.querySelector('kbd')).toHaveTextContent('E');
    expect(screen.getByRole('button', { name: 'Trigger' })).toHaveAttribute(
      'aria-describedby',
      tip.id,
    );
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('tooltip')).toBeNull();
    expect(screen.getByRole('button')).not.toHaveAttribute('aria-describedby');
  });

  it('waits before showing on hover and hides when the pointer leaves', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    render(
      <Tooltip label="Edit">
        <button type="button">Trigger</button>
      </Tooltip>,
    );
    await user.hover(screen.getByRole('button'));
    expect(screen.queryByRole('tooltip')).toBeNull();
    act(() => {
      vi.advanceTimersByTime(450);
    });
    expect(screen.getByRole('tooltip')).toBeInTheDocument();
    await user.unhover(screen.getByRole('button'));
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('hides on blur', async () => {
    const user = userEvent.setup();
    render(
      <Tooltip label="Edit">
        <button type="button">Trigger</button>
      </Tooltip>,
    );
    await user.tab();
    expect(screen.getByRole('tooltip')).toBeInTheDocument();
    await user.tab();
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('does not show for a click focus', async () => {
    const user = userEvent.setup();
    render(
      <Tooltip label="Edit">
        <button type="button">Trigger</button>
      </Tooltip>,
    );
    await user.click(screen.getByRole('button'));
    expect(screen.queryByRole('tooltip')).toBeNull();
  });
});
