import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json, problem } from '../../../test/fakeApi';
import { DETAIL, ENTRY_ID, OTHER_ID, entry, memoryServer } from '../../../test/memoryServer';
import { renderApp } from '../../../test/renderApp';
import type { Consolidation, UpkeepEntry } from './queries';

const STATUS = '/api/v1/memory/consolidation';

function upkeep(overrides: Partial<UpkeepEntry> = {}): UpkeepEntry {
  return {
    id: ENTRY_ID,
    title: 'Resume point',
    kind: 'knowledge',
    projectKey: null,
    at: 1_800_000_000_000,
    codeChanged: false,
    codeGone: false,
    ...overrides,
  };
}

function status(overrides: Partial<Consolidation> = {}): Consolidation {
  return {
    enabled: true,
    lastRun: {
      ranAt: 1_800_000_000_000,
      day: '2027-01-15',
      manual: false,
      stale: 1,
      unused: 2,
      duplicateGroups: 3,
      duplicatesTruncated: false,
      descriptionsFilled: 4,
    },
    stale: { total: 1, items: [upkeep()] },
    unused: { total: 2, items: [upkeep({ title: 'Old note', projectKey: 'ARC' })] },
    ...overrides,
  };
}

describe('the consolidation panel', () => {
  it('shows the last findings and what waits for a look', async () => {
    memoryServer({ [`GET ${STATUS}`]: () => json(200, status()) });
    renderApp('/memory?view=upkeep');
    const counts = within(await screen.findByLabelText('Last findings'));
    expect(counts.getByText('Duplicate groups').nextSibling).toHaveTextContent('3');
    expect(counts.getByText('Descriptions filled').nextSibling).toHaveTextContent('4');
    expect(screen.getByText('Last run', { exact: false })).toHaveTextContent('on schedule');
    const stale = within(screen.getByRole('list', { name: 'Stale entries' }));
    expect(stale.getByRole('link', { name: 'Resume point' })).toHaveAttribute(
      'href',
      `/memory?entry=${ENTRY_ID}`,
    );
    const unused = within(screen.getByRole('list', { name: 'Unused entries' }));
    expect(unused.getByRole('link', { name: 'Old note' })).toHaveAttribute(
      'href',
      expect.stringContaining('project=ARC'),
    );
    expect(screen.getByRole('button', { name: 'New entry' })).toBeDisabled();
  });

  it('says when linked code changed or went away', async () => {
    memoryServer({
      [`GET ${STATUS}`]: () =>
        json(
          200,
          status({
            stale: {
              total: 2,
              items: [
                upkeep({ title: 'Parser notes', codeChanged: true }),
                upkeep({ id: OTHER_ID, title: 'Old module', codeGone: true }),
              ],
            },
          }),
        ),
    });
    renderApp('/memory?view=upkeep');
    const stale = within(await screen.findByRole('list', { name: 'Stale entries' }));
    const rows = stale.getAllByRole('listitem');
    expect(rows[0]).toHaveTextContent('Code changed');
    expect(rows[0]).not.toHaveTextContent('Code gone');
    expect(rows[1]).toHaveTextContent('Code gone');
  });

  it('says since when use is tracked instead of listing unused entries too early', async () => {
    memoryServer({
      [`GET ${STATUS}`]: () =>
        json(200, status({ trackingSince: Date.now() - 5 * 24 * 60 * 60 * 1000 })),
    });
    renderApp('/memory?view=upkeep');
    expect(await screen.findByText(/Use is tracked since/)).toBeInTheDocument();
    expect(screen.queryByRole('list', { name: 'Unused entries' })).not.toBeInTheDocument();
  });

  it('says so before the first run', async () => {
    memoryServer({
      [`GET ${STATUS}`]: () =>
        json(
          200,
          status({
            lastRun: null,
            stale: { total: 0, items: [] },
            unused: { total: 0, items: [] },
          }),
        ),
    });
    renderApp('/memory?view=upkeep');
    expect(await screen.findByText('Not run yet.')).toBeInTheDocument();
    expect(screen.getByText('No stale entry.')).toBeInTheDocument();
  });

  it('switches the daily pass and runs it now', async () => {
    let enabled = true;
    let ran = 0;
    memoryServer({
      [`GET ${STATUS}`]: () => json(200, status({ enabled })),
      [`PUT ${STATUS}/settings`]: async (request) => {
        const body = (await request.json()) as { enabled: boolean };
        enabled = body.enabled;
        return json(200, { enabled, lastRun: null });
      },
      [`POST ${STATUS}/run`]: () => {
        ran += 1;
        return json(200, status().lastRun);
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=upkeep');
    const toggle = await screen.findByRole('switch', { name: 'Run daily' });
    expect(toggle).toBeChecked();
    await user.click(toggle);
    await screen.findByRole('switch', { name: 'Run daily', checked: false });
    await user.click(screen.getByRole('button', { name: 'Run now' }));
    await screen.findByRole('button', { name: 'Run now' });
    expect(ran).toBe(1);
  });

  it('marks a stale entry as reviewed at its version', async () => {
    let sent: { version: number; reviewAt?: number } | null = null;
    memoryServer({
      [`GET ${STATUS}`]: () => json(200, status()),
      [`GET ${DETAIL}`]: () => json(200, entry({ version: 7 })),
      [`POST ${DETAIL}/review`]: async (request) => {
        sent = (await request.json()) as { version: number };
        return json(200, entry({ version: 8 }));
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=upkeep');
    const button = await screen.findByRole('button', { name: 'Mark Resume point as reviewed' });
    await user.click(button);
    expect(sent).toEqual({ version: 7 });
  });

  it('tells a refused run', async () => {
    memoryServer({
      [`GET ${STATUS}`]: () => json(200, status()),
      [`POST ${STATUS}/run`]: () =>
        problem(409, 'memory-consolidation-running', 'a consolidation is running'),
    });
    const user = userEvent.setup();
    renderApp('/memory?view=upkeep');
    await user.click(await screen.findByRole('button', { name: 'Run now' }));
    expect(
      await screen.findByText('A consolidation is running right now. Try again in a moment.'),
    ).toBeInTheDocument();
  });
});
