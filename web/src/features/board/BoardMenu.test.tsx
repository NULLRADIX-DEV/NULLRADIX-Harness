import { render, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BoardMenu } from './BoardMenu';

describe('BoardMenu', () => {
  it('opens on a click and hands the chosen action over', async () => {
    const onChoose = vi.fn();
    render(<BoardMenu hasBoard canFetch onChoose={onChoose} />);
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    const items = screen.getAllByRole('menuitem').map((item) => item.textContent);
    expect(items).toEqual([
      'New board',
      'Rename board',
      'Repository',
      'Fetch tickets from another board',
      'Tickets from text',
      'Specs',
      'Delete board',
      'All boards',
    ]);
    await userEvent.click(screen.getByRole('menuitem', { name: 'Rename board' }));
    expect(onChoose).toHaveBeenCalledWith('rename');
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Boards' })).toHaveFocus();
  });

  it('keeps the items of the shown board off while there is none', async () => {
    const onChoose = vi.fn();
    render(<BoardMenu hasBoard={false} canFetch={false} onChoose={onChoose} />);
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    expect(screen.getByRole('menuitem', { name: 'New board' })).toBeEnabled();
    expect(screen.getByRole('menuitem', { name: 'All boards' })).toBeEnabled();
    for (const name of [
      'Rename board',
      'Repository',
      'Fetch tickets from another board',
      'Tickets from text',
      'Specs',
      'Delete board',
    ]) {
      expect(screen.getByRole('menuitem', { name })).toBeDisabled();
    }
    await userEvent.click(screen.getByRole('menuitem', { name: 'Delete board' }));
    expect(onChoose).not.toHaveBeenCalled();
  });

  it('keeps the fetch item off while the project has no other board', async () => {
    const onChoose = vi.fn();
    render(<BoardMenu hasBoard canFetch={false} onChoose={onChoose} />);
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    const fetch = screen.getByRole('menuitem', { name: 'Fetch tickets from another board' });
    expect(fetch).toBeDisabled();
    expect(screen.getByRole('menuitem', { name: 'Rename board' })).toBeEnabled();
    await userEvent.click(fetch);
    expect(onChoose).not.toHaveBeenCalled();
  });

  it('hands the fetch action over once another board exists', async () => {
    const onChoose = vi.fn();
    render(<BoardMenu hasBoard canFetch onChoose={onChoose} />);
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    await userEvent.click(
      screen.getByRole('menuitem', { name: 'Fetch tickets from another board' }),
    );
    expect(onChoose).toHaveBeenCalledWith('fetch');
  });

  it('hands the specs action over', async () => {
    const onChoose = vi.fn();
    render(<BoardMenu hasBoard canFetch onChoose={onChoose} />);
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Specs' }));
    expect(onChoose).toHaveBeenCalledWith('specs');
  });

  it('closes on Escape and on a click outside', async () => {
    render(
      <>
        <BoardMenu hasBoard canFetch onChoose={vi.fn()} />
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
  it('puts the focus on the first item and moves it with the arrow keys', async () => {
    render(<BoardMenu hasBoard canFetch onChoose={vi.fn()} />);
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    const item = (name: string) => screen.getByRole('menuitem', { name });
    expect(item('New board')).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(item('Rename board')).toHaveFocus();
    await userEvent.keyboard('{End}');
    expect(item('All boards')).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(item('New board')).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(item('All boards')).toHaveFocus();
    await userEvent.keyboard('{Home}');
    expect(item('New board')).toHaveFocus();
  });

  it('skips the items that are off', async () => {
    render(<BoardMenu hasBoard={false} canFetch={false} onChoose={vi.fn()} />);
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    expect(screen.getByRole('menuitem', { name: 'New board' })).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(screen.getByRole('menuitem', { name: 'All boards' })).toHaveFocus();
  });

  it('closes when the focus leaves by Tab and goes on from the button', async () => {
    render(
      <>
        <BoardMenu hasBoard canFetch onChoose={vi.fn()} />
        <button type="button">after</button>
      </>,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
    await userEvent.tab();
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'after' })).toHaveFocus();
  });
});
