import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';

describe('GlobalShortcuts', () => {
  it('opens the help with a question mark and lists the groups and Ctrl+K', async () => {
    boardServer();
    renderApp('/board');
    await screen.findByRole('heading', { level: 1, name: 'ARC board' });
    await userEvent.keyboard('?');
    const help = await screen.findByRole('dialog', { name: 'Keyboard shortcuts' });
    for (const group of ['General', 'Go to']) {
      expect(within(help).getByRole('region', { name: group })).toBeInTheDocument();
    }
    expect(within(help).getByText('Search and commands, also in a field')).toBeInTheDocument();
    expect(within(help).getByText('Inbox')).toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('opens the new ticket dialog with C and the palette with a slash', async () => {
    boardServer();
    renderApp('/board');
    await screen.findByRole('heading', { level: 1, name: 'ARC board' });
    await userEvent.keyboard('c');
    expect(await screen.findByRole('dialog', { name: /New ticket/ })).toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    await userEvent.keyboard('/');
    expect(await screen.findByRole('dialog', { name: 'Search and commands' })).toBeInTheDocument();
  });

  it('goes to the memory page with G then M', async () => {
    boardServer();
    const { router } = renderApp('/board');
    await screen.findByRole('heading', { level: 1, name: 'ARC board' });
    await userEvent.keyboard('gm');
    expect(router.state.location.pathname).toBe('/memory');
  });
});
