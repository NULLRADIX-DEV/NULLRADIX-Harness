import { screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json } from '../../../test/fakeApi';
import { DETAIL, entry, memoryServer } from '../../../test/memoryServer';
import { renderApp } from '../../../test/renderApp';

describe('the review date of an entry', () => {
  it('shows a stale entry and clears its date with Reviewed', async () => {
    let sent: unknown = null;
    memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ version: 4, reviewAt: 1000 })),
      [`POST ${DETAIL}/review`]: async (request) => {
        sent = await request.json();
        return json(200, entry({ version: 5 }));
      },
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${entry().id}`);
    expect(await screen.findByText('Stale')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Reviewed' }));
    expect(sent).toEqual({ version: 4 });
  });

  it('sets a date ninety days ahead for an entry without one', async () => {
    let sent: { version: number; reviewAt?: number } | null = null;
    memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ version: 2 })),
      [`POST ${DETAIL}/review`]: async (request) => {
        sent = (await request.json()) as { version: number; reviewAt?: number };
        return json(200, entry({ version: 3 }));
      },
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${entry().id}`);
    expect(await screen.findByText('No review date')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Review in 90 days' }));
    expect(sent).not.toBeNull();
    const reviewAt = (sent as unknown as { reviewAt: number }).reviewAt;
    expect(reviewAt - Date.now()).toBeGreaterThan(89 * 24 * 60 * 60 * 1000);
  });
});
