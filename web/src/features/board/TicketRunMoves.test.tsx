import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import { dispatchRun } from '../../test/runFixtures';
import type { Ticket } from '../tickets/queries';

const KEY = 'ARC-0001';
const MOVE = `POST /api/v1/tickets/${KEY}/move`;

async function openIn(column: string, change: Partial<Ticket> = {}) {
  const fake = boardServer({ entries: [entry(ticket(change))] });
  renderApp('/board');
  const region = await screen.findByRole('region', { name: column });
  await userEvent.click(await within(region).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  return { fake, panel: within(panel) };
}

describe('moves of the panel and run columns', () => {
  it('offers no Undo when the ticket leaves a run column', async () => {
    const { panel } = await openIn('In progress', { status: 'in-progress', column: 'in-progress' });
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Planned');

    expect(await screen.findByText(`${KEY} moved to Planned`)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Undo' })).not.toBeInTheDocument();
  });

  it('does not undo into the old status once a run has taken the ticket', async () => {
    const { fake, panel } = await openIn('Backlog');
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Planned');
    expect(await screen.findByText(`${KEY} moved to Planned`)).toBeInTheDocument();

    fake.bumpElsewhere(KEY, { status: 'in-progress', column: 'in-progress' });
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(
      await screen.findByText(
        `${KEY} is in In progress now, a run has started; the move was not undone.`,
      ),
    ).toBeInTheDocument();
    expect(fake.api.requests(MOVE)).toHaveLength(1);
  });

  it('does not undo while a run holds the ticket', async () => {
    const { fake, panel } = await openIn('Backlog');
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Planned');
    expect(await screen.findByText(`${KEY} moved to Planned`)).toBeInTheDocument();

    fake.api.set('GET /api/v1/runs', () =>
      json(200, { items: [dispatchRun({ status: 'running', finishedAt: null })] }),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(
      await screen.findByText(`${KEY} is held by run "ARC-0001 work"; the move was not undone.`),
    ).toBeInTheDocument();
    expect(fake.api.requests(MOVE)).toHaveLength(1);
  });

  it('leads a refused move into planning to the repository from the panel', async () => {
    const { fake, panel } = await openIn('Backlog');
    fake.api.set(MOVE, () => problem(422, 'plan-no-repo', 'ARC-0001 is not on a board'));
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'In planning');

    await userEvent.click(await panel.findByRole('link', { name: 'Link a repository' }));
    expect(await screen.findByRole('dialog', { name: 'Repository of Main' })).toBeVisible();
  });
});
