import { fireEvent, screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';

const STORED = 'nullradix-panel-width';

beforeEach(() => {
  Element.prototype.setPointerCapture = vi.fn();
  boardServer({ entries: [entry(ticket({ title: 'Width ticket' }))] });
});

async function open() {
  renderApp('/board?ticket=ARC-0001');
  const dialog = await screen.findByRole('dialog', { name: 'Ticket ARC-0001' });
  return { dialog, handle: screen.getByRole('separator', { name: 'Resize the ticket panel' }) };
}

describe('ticket panel width', () => {
  it('uses the stored width', async () => {
    window.localStorage.setItem(STORED, '640');
    const { dialog } = await open();
    expect(dialog.style.getPropertyValue('--db-panel-width')).toBe('640px');
  });

  it('keeps the automatic width without a stored one', async () => {
    const { dialog } = await open();
    expect(dialog.style.getPropertyValue('--db-panel-width')).toBe('');
  });

  it.each(['junk', '-600', '479', '2401', '640.5', 'NaN', '1e3', ''])(
    'ignores %j in the storage',
    async (raw) => {
      window.localStorage.setItem(STORED, raw);
      const { dialog } = await open();
      expect(dialog.style.getPropertyValue('--db-panel-width')).toBe('');
    },
  );

  it('stores the width of a key press and keeps it for the next ticket', async () => {
    window.localStorage.setItem(STORED, '600');
    const user = userEvent.setup();
    const { dialog, handle } = await open();
    handle.focus();
    await user.keyboard('{ArrowLeft}');
    expect(window.localStorage.getItem(STORED)).toBe('616');
    expect(dialog.style.getPropertyValue('--db-panel-width')).toBe('616px');

    await user.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    await user.click(await screen.findByText('Width ticket'));
    const reopened = await screen.findByRole('dialog', { name: 'Ticket ARC-0001' });
    expect(reopened.style.getPropertyValue('--db-panel-width')).toBe('616px');
  });

  it('removes the stored width on Enter', async () => {
    window.localStorage.setItem(STORED, '600');
    const user = userEvent.setup();
    const { dialog, handle } = await open();
    handle.focus();
    await user.keyboard('{Enter}');
    expect(window.localStorage.getItem(STORED)).toBeNull();
    expect(dialog.style.getPropertyValue('--db-panel-width')).toBe('');
  });

  it('writes the width while dragging and stores it on release', async () => {
    window.localStorage.setItem(STORED, '600');
    const { dialog, handle } = await open();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 500 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 450 });
    expect(dialog.style.getPropertyValue('--db-panel-width')).toBe('650px');
    expect(window.localStorage.getItem(STORED)).toBe('600');
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 450 });
    expect(window.localStorage.getItem(STORED)).toBe('650');
  });

  it('stays open when a drag is released outside the panel', async () => {
    const { handle } = await open();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 500 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 300 });
    fireEvent.pointerUp(document.body, { pointerId: 1, clientX: 300 });
    fireEvent.click(document.body);
    expect(screen.getByRole('dialog', { name: 'Ticket ARC-0001' })).toBeInTheDocument();
  });

  it('closes on Escape outside a drag, and a drag Escape only ends the drag', async () => {
    window.localStorage.setItem(STORED, '600');
    const { dialog, handle } = await open();
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 500 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 450 });
    fireEvent.keyDown(handle, { key: 'Escape' });
    expect(dialog.style.getPropertyValue('--db-panel-width')).toBe('600px');
    expect(screen.getByRole('dialog', { name: 'Ticket ARC-0001' })).toBeInTheDocument();

    fireEvent.keyDown(handle, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
  });
});
