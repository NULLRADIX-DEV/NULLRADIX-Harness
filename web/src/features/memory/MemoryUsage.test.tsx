import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json } from '../../test/fakeApi';
import {
  DETAIL,
  ENTRY_ID,
  LIST,
  OTHER_ID,
  memoryServer,
  page,
  summary,
} from '../../test/memoryServer';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';

const USAGE = '/api/v1/memory/usage';
const DAY = Date.UTC(2026, 11, 12, 12);

function titles(): string[] {
  return screen
    .getAllByRole('button')
    .filter((button) => button.hasAttribute('data-memory-id'))
    .map((button) => within(button).getByText(/Busy|Idle|Fresh/).textContent);
}

const ITEMS = [
  summary({ id: ENTRY_ID, title: 'Busy', summary: '', updatedAt: 50 }),
  summary({ id: OTHER_ID, title: 'Idle', summary: '', updatedAt: 20 }),
  summary({ id: 'fresh', title: 'Fresh', summary: '', updatedAt: 60 }),
];

describe('the use of entries on the memory page', () => {
  it('shows the count and last day on a row, and Unused for an entry never used', async () => {
    memoryServer({
      [`GET ${LIST}`]: () => page(ITEMS),
      [`GET ${USAGE}`]: () =>
        json(200, { items: [{ entryId: ENTRY_ID, count: 7, lastUsedAt: DAY }] }),
    });
    renderApp('/memory');
    const busy = within(await screen.findByRole('button', { name: /Busy/ }));
    expect(await busy.findByText(/^7\u00d7 \u00b7 /)).toBeInTheDocument();
    expect(busy.getByTitle(/^7 uses, last /)).toBeInTheDocument();
    expect(
      within(screen.getByRole('button', { name: /Fresh/ })).getByText('Unused'),
    ).toBeInTheDocument();
  });

  it('sorts the unused first and the least used first, kept in the address', async () => {
    memoryServer({
      [`GET ${LIST}`]: () => page(ITEMS),
      [`GET ${USAGE}`]: () =>
        json(200, {
          items: [
            { entryId: ENTRY_ID, count: 7, lastUsedAt: DAY },
            { entryId: OTHER_ID, count: 2, lastUsedAt: DAY - 1000 },
          ],
        }),
    });
    renderApp('/memory');
    await screen.findByRole('button', { name: /Fresh/ });
    // by kind first: the newest change stays first inside its group
    await choose(screen.getByRole('combobox', { name: 'Sort' }), 'Unused first');
    await within(await screen.findByRole('list', { name: 'Memory entries' })).findAllByRole(
      'listitem',
    );
    expect(titles()).toEqual(['Fresh', 'Idle', 'Busy']);
    await choose(screen.getByRole('combobox', { name: 'Sort' }), 'Least used');
    expect(titles()).toEqual(['Fresh', 'Idle', 'Busy']);
    await choose(screen.getByRole('combobox', { name: 'Sort' }), 'Sort: by kind');
    expect(titles()).toEqual(['Busy', 'Idle', 'Fresh']);
  });

  it('puts the use into the accessible name of a row, not only its tooltip', async () => {
    memoryServer({
      [`GET ${LIST}`]: () => page(ITEMS),
      [`GET ${USAGE}`]: () =>
        json(200, { items: [{ entryId: ENTRY_ID, count: 7, lastUsedAt: DAY }] }),
    });
    renderApp('/memory');
    expect(await screen.findByRole('button', { name: /Busy.*7 uses, last / })).toBeInTheDocument();
  });

  it('waits for the last page before it sorts by use', async () => {
    let release: () => void = () => undefined;
    const second = new Promise<void>((resolve) => {
      release = resolve;
    });
    memoryServer({
      [`GET ${LIST}`]: async (request) => {
        const cursor = new URL(request.url).searchParams.get('before');
        if (cursor === null) return page(ITEMS.slice(0, 2), 'next');
        await second;
        return page(ITEMS.slice(2));
      },
      [`GET ${USAGE}`]: () =>
        json(200, { items: [{ entryId: ENTRY_ID, count: 7, lastUsedAt: DAY }] }),
    });
    renderApp('/memory?sort=unused');
    expect(await screen.findByText('Loading all entries to sort them by use.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Busy/ })).not.toBeInTheDocument();
    release();
    await screen.findByRole('button', { name: /Fresh/ });
    expect(screen.queryByText('Loading all entries to sort them by use.')).not.toBeInTheDocument();
    expect(titles()).toEqual(['Idle', 'Fresh', 'Busy']);
  });

  it('shows the use in the open entry', async () => {
    memoryServer({
      [`GET ${LIST}`]: () => page(ITEMS),
      [`GET ${DETAIL}`]: () => json(200, { ...ITEMS[0], body: 'Text', createdAt: 1, tags: [] }),
      [`GET ${USAGE}`]: () =>
        json(200, { items: [{ entryId: ENTRY_ID, count: 1, lastUsedAt: DAY }] }),
    });
    const user = userEvent.setup();
    renderApp('/memory');
    await user.click(await screen.findByRole('button', { name: /Busy/ }));
    const note = await screen.findByText('Approximate; refreshed on reload or focus.');
    expect(note.parentElement).toHaveTextContent(/^1 use, last /);
  });

  it('keeps the list readable when the counts cannot be loaded', async () => {
    memoryServer({ [`GET ${LIST}`]: () => page(ITEMS) });
    renderApp('/memory?sort=unused');
    expect(await screen.findByRole('button', { name: /Busy/ })).toBeInTheDocument();
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByRole('button', { name: 'Try again' })).toBeInTheDocument();
    expect(
      within(screen.getByRole('button', { name: /Busy/ })).queryByText('Unused'),
    ).not.toBeInTheDocument();
  });
});
