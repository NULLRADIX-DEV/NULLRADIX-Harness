import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json } from '../../test/fakeApi';
import { LIST, entry, memoryServer, page, summary } from '../../test/memoryServer';
import { renderApp } from '../../test/renderApp';
import { JOURNAL_PAGE } from './MemoryJournal';

const DAY_ONE = '0190a0b0-0000-7000-8000-00000000bb01';
const DAY_TWO = '0190a0b0-0000-7000-8000-00000000bb02';

function day(id: string, title: string, line: string) {
  return summary({
    id,
    title,
    kind: 'journal',
    scope: 'project',
    projectKey: 'ARC',
    origin: 'agent',
    proposedBy: 'run:r1',
    summary: line,
    excerpt: line,
  });
}

describe('Memory journal view', () => {
  it('lists the days of the project newest first and opens one beside the list', async () => {
    const api = memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          day(DAY_ONE, '2026-12-11', '- 09:00 run:r1: older'),
          day(DAY_TWO, '2026-12-12', '- 13:05 run:r1: newer'),
        ]),
      [`GET ${LIST}/${DAY_TWO}`]: () =>
        json(
          200,
          entry({
            id: DAY_TWO,
            kind: 'journal',
            title: '2026-12-12',
            body: '- 13:05 run:r1: newer\n- 13:06 session:s2: second',
          }),
        ),
    });
    renderApp('/memory?project=ARC&view=journal');

    const rows = await screen.findAllByRole('button', { name: /2026-12-1/ });
    const newest = rows[0];
    if (newest === undefined) throw new Error('no journal row');
    expect(rows.map((row) => within(row).getByText(/^2026-12-1\d$/).textContent)).toEqual([
      '2026-12-12',
      '2026-12-11',
    ]);
    expect(within(newest).getByText('Agent (run:r1)')).toBeInTheDocument();
    // the list request, not the count of proposals the page asks for as well
    const sent = api
      .requests(`GET ${LIST}`)
      .map((request) => new URL(request.url).searchParams)
      .find((params) => params.get('limit') === String(JOURNAL_PAGE));
    expect(sent?.get('kind')).toBe('journal');
    expect(sent?.get('project')).toBe('ARC');
    expect(sent?.get('state')).toBe('active');
    // the journal has no filters and nothing to create by hand
    expect(screen.queryByRole('searchbox')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'New entry' })).toBeDisabled();

    await userEvent.click(newest);
    expect(await screen.findByText(/second/)).toBeInTheDocument();
    // the person can edit a day; its kind shows as the Journal it is
    await userEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    expect(await screen.findByRole('combobox', { name: 'Kind' })).toHaveTextContent('Journal');
    expect(screen.getByRole('button', { name: /2026-12-12/ })).toHaveAttribute(
      'aria-current',
      'true',
    );
  });

  it('loads further days only when asked', async () => {
    const api = memoryServer({
      [`GET ${LIST}`]: (request) =>
        new URL(request.url).searchParams.get('before') === 'cursor-1'
          ? page([day(DAY_ONE, '2026-12-11', '- 09:00 run:r1: older')])
          : page([day(DAY_TWO, '2026-12-12', '- 13:05 run:r1: newer')], 'cursor-1'),
    });
    renderApp('/memory?project=ARC&view=journal');

    expect(await screen.findByRole('button', { name: /2026-12-12/ })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /2026-12-11/ })).not.toBeInTheDocument();
    const journalRequests = () =>
      api
        .requests(`GET ${LIST}`)
        .filter((request) => new URL(request.url).searchParams.get('kind') === 'journal');
    expect(journalRequests()).toHaveLength(1);

    await userEvent.click(screen.getByRole('button', { name: 'Load more' }));
    expect(await screen.findByRole('button', { name: /2026-12-11/ })).toBeInTheDocument();
    expect(journalRequests()).toHaveLength(2);
    expect(screen.queryByRole('button', { name: 'Load more' })).not.toBeInTheDocument();
  });

  it('says so when the project has no journal yet', async () => {
    memoryServer({ [`GET ${LIST}`]: () => page([]) });
    renderApp('/memory?project=ARC&view=journal');
    expect(await screen.findByText('No journal for ARC yet.')).toBeInTheDocument();
  });

  it('offers the Journal view for a project only', async () => {
    memoryServer();
    const { router } = renderApp('/memory?project=ARC');
    await userEvent.click(await screen.findByRole('radio', { name: 'Journal' }));
    await waitFor(() => {
      expect(router.state.location.search).toContain('view=journal');
    });
    await userEvent.click(screen.getByRole('button', { name: /General/ }));
    await waitFor(() => {
      expect(router.state.location.search).not.toContain('view=journal');
    });
    expect(screen.queryByRole('radio', { name: 'Journal' })).not.toBeInTheDocument();
  });
});
