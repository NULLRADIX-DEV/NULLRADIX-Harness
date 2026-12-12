import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json, problem } from '../../../test/fakeApi';
import { PROJECT_ID, memoryServer } from '../../../test/memoryServer';
import { renderApp } from '../../../test/renderApp';
import type { MemoryGap } from './queries';

const GAPS = '/api/v1/memory/gaps';

function gap(overrides: Partial<MemoryGap> = {}): MemoryGap {
  return {
    query: 'docker compose',
    scope: 'any',
    count: 3,
    lastSeenAt: 1_800_000_000_000,
    ...overrides,
  };
}

function rowAt(rows: HTMLElement[], index: number) {
  const row = rows[index];
  if (row === undefined) throw new Error(`no row ${String(index)}`);
  return within(row);
}

describe('the searches without a hit', () => {
  it('lists them with their scope, count and last time', async () => {
    memoryServer({
      [`GET ${GAPS}`]: () =>
        json(200, {
          items: [
            gap(),
            gap({ query: 'terraform', scope: `project:${PROJECT_ID}`, count: 1 }),
            gap({ query: 'rules', scope: 'global', count: 2 }),
          ],
        }),
    });
    renderApp('/memory?view=gaps');
    const list = within(await screen.findByRole('list', { name: 'Searches without a hit' }));
    const rows = list.getAllByRole('listitem');
    expect(rows).toHaveLength(3);
    expect(rowAt(rows, 0).getByText('docker compose')).toBeInTheDocument();
    expect(rowAt(rows, 0).getByText('All areas')).toBeInTheDocument();
    expect(rowAt(rows, 0).getByText('3 times')).toBeInTheDocument();
    expect(rowAt(rows, 1).getByText('ARC')).toBeInTheDocument();
    expect(rowAt(rows, 1).getByText('1 time')).toBeInTheDocument();
    expect(rowAt(rows, 2).getByText('General')).toBeInTheDocument();
    // the areas belong to entries
    expect(screen.queryByRole('navigation', { name: /areas/i })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'New entry' })).toBeDisabled();
  });

  it('says so when there is none', async () => {
    memoryServer({ [`GET ${GAPS}`]: () => json(200, { items: [] }) });
    renderApp('/memory?view=gaps');
    expect(await screen.findByText('No search without a hit.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Clear all' })).toBeDisabled();
  });

  it('dismisses one search by its words and scope and lists the rest', async () => {
    let items = [gap(), gap({ query: 'terraform', scope: 'global' })];
    const api = memoryServer({
      [`GET ${GAPS}`]: () => json(200, { items }),
      [`DELETE ${GAPS}`]: (request) => {
        const sent = new URL(request.url).searchParams;
        items = items.filter(
          (item) => item.query !== sent.get('query') || item.scope !== sent.get('scope'),
        );
        return new Response(null, { status: 204 });
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=gaps');
    await user.click(await screen.findByRole('button', { name: 'Dismiss the search terraform' }));
    await screen.findByText('docker compose');
    expect(screen.queryByText('terraform')).not.toBeInTheDocument();
    const sent = new URL(api.requests(`DELETE ${GAPS}`)[0]?.url ?? 'http://localhost/');
    expect(sent.searchParams.get('query')).toBe('terraform');
    expect(sent.searchParams.get('scope')).toBe('global');
  });

  it('shows the refusal of a dismissal', async () => {
    memoryServer({
      [`GET ${GAPS}`]: () => json(200, { items: [gap()] }),
      [`DELETE ${GAPS}`]: () => problem(404, 'memory-gap-not-found', 'gone'),
    });
    const user = userEvent.setup();
    renderApp('/memory?view=gaps');
    await user.click(await screen.findByRole('button', { name: /Dismiss the search/ }));
    expect(await screen.findByText('That search is already gone.')).toBeInTheDocument();
  });

  it('clears all after a confirmation', async () => {
    let items = [gap(), gap({ query: 'terraform' })];
    const api = memoryServer({
      [`GET ${GAPS}`]: () => json(200, { items }),
      [`POST ${GAPS}/clear`]: () => {
        items = [];
        return json(200, { cleared: 2 });
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=gaps');
    await user.click(await screen.findByRole('button', { name: 'Clear all' }));
    const dialog = await screen.findByRole('alertdialog');
    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(api.requests(`POST ${GAPS}/clear`)).toHaveLength(0);
    await user.click(screen.getByRole('button', { name: 'Clear all' }));
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Clear all' }),
    );
    expect(await screen.findByText('No search without a hit.')).toBeInTheDocument();
    expect(api.requests(`POST ${GAPS}/clear`)).toHaveLength(1);
  });

  it('offers a retry when the list cannot be loaded', async () => {
    let fail = true;
    memoryServer({
      [`GET ${GAPS}`]: () =>
        fail ? problem(500, 'internal', 'boom') : json(200, { items: [gap()] }),
    });
    const user = userEvent.setup();
    renderApp('/memory?view=gaps');
    const retry = await screen.findByRole('button', { name: 'Try again' });
    fail = false;
    await user.click(retry);
    expect(await screen.findByText('docker compose')).toBeInTheDocument();
  });
});
