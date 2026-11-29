import { render, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BoardMenu } from './BoardMenu';

describe('BoardMenu', () => {
  it('opens on a click and hands the chosen action over', async () => {
    const onChoose = vi.fn();
    render(<BoardMenu hasBoard onChoose={onChoose} />);
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    const items = screen.getAllByRole('menuitem').map((item) => item.textContent);
    expect(items).toEqual(['New board', 'Rename board', 'Repository', 'Delete board']);
    await userEvent.click(screen.getByRole('menuitem', { name: 'Rename board' }));
    expect(onChoose).toHaveBeenCalledWith('rename');
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Boards' })).toHaveFocus();
  });

  it('keeps the items of the shown board off while there is none', async () => {
    const onChoose = vi.fn();
    render(<BoardMenu hasBoard={false} onChoose={onChoose} />);
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    expect(screen.getByRole('menuitem', { name: 'New board' })).toBeEnabled();
    for (const name of ['Rename board', 'Repository', 'Delete board']) {
      expect(screen.getByRole('menuitem', { name })).toBeDisabled();
    }
    await userEvent.click(screen.getByRole('menuitem', { name: 'Delete board' }));
    expect(onChoose).not.toHaveBeenCalled();
  });

  it('closes on Escape and on a click outside', async () => {
    render(
      <>
        <BoardMenu hasBoard onChoose={vi.fn()} />
        <p>elsewhere</p>
      </>,
    );
    const trigger = screen.getByRole('button', { name: 'Boards' });
    await userEvent.click(trigger);
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    await userEvent.click(trigger);
    expect(trigger).toHaveAttribute('aria-expanded', 'true');
    await userEvent.click(screen.getByText('elsewhere'));
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  });
});
