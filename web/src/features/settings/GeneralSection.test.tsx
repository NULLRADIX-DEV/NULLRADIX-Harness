import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { setupServer } from '../../test/setupServer';

const AUTOSTART = 'GET /api/v1/settings/autostart';

async function guideButton() {
  const button = await screen.findByRole('button', { name: 'Show the get started guide' });
  await waitFor(() => {
    expect(button).toBeEnabled();
  });
  return button;
}

describe('the get started guide in the general settings', () => {
  it('shows the guide again: clears the dismissal and opens the page', async () => {
    const { saved } = setupServer({}, { setupDismissed: true });
    const { router } = renderApp('/settings#general');
    await userEvent.click(await guideButton());
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/setup');
    });
    expect(saved.patches).toEqual([{ setupDismissed: false }]);
    expect(saved.state().setupDismissed).toBe(false);
    const nav = within(screen.getByRole('navigation', { name: 'Main navigation' }));
    expect(await nav.findByRole('link', { name: 'Get started' })).toBeVisible();
  });

  it('stays in the settings and says why when the change could not be saved', async () => {
    setupServer(
      {},
      { setupDismissed: true },
      { 'PATCH /api/v1/settings/interface': () => problem(500, 'internal', 'boom') },
    );
    const { router } = renderApp('/settings#general');
    await userEvent.click(await guideButton());
    expect(await screen.findByText('Could not save the setting.')).toBeVisible();
    expect(router.state.location.pathname).toBe('/settings');
  });

  it('keeps the login switch beside it', async () => {
    setupServer(
      {},
      {},
      {
        [AUTOSTART]: () => json(200, { available: true, enabled: false }),
      },
    );
    renderApp('/settings#general');
    expect(
      await screen.findByRole('switch', { name: 'Start NULLRADIX when I log in' }),
    ).toBeVisible();
    expect(await guideButton()).toBeVisible();
  });
});
