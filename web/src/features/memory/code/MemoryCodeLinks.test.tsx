import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import {
  PROJECT_ID,
  REPO,
  STATE_ROUTE,
  SYMBOLS_ROUTE,
  answer,
  codeMapServer,
  mapOf,
  symbol,
} from '../../../test/codeMapServer';
import { json } from '../../../test/fakeApi';
import { DETAIL, ENTRY_ID, entry } from '../../../test/memoryServer';
import { renderApp } from '../../../test/renderApp';
import type { CodeLink } from './queries';

const LINKS = `${DETAIL}/code-links`;
const PROJECT_ENTRY = entry({ scope: 'project', projectId: PROJECT_ID });

function link(overrides: Partial<CodeLink> = {}): CodeLink {
  return {
    id: 7,
    kind: 'symbol',
    repositoryId: REPO.id,
    path: 'src/lib.rs',
    symbol: 'arches::build',
    fingerprint: 'a'.repeat(64),
    createdAt: 1_700_000_000_000,
    missingAt: null,
    changedAt: null,
    ...overrides,
  };
}

async function openCode(user: ReturnType<typeof userEvent.setup>) {
  renderApp(`/memory?entry=${ENTRY_ID}`);
  await user.click(await screen.findByRole('tab', { name: 'Code' }));
}

describe('the code links of an entry', () => {
  it('lists the links and marks changed and gone code', async () => {
    codeMapServer({
      [`GET ${DETAIL}`]: () => json(200, PROJECT_ENTRY),
      [`GET ${LINKS}`]: () =>
        json(200, {
          items: [
            link({ changedAt: 1_700_000_100_000 }),
            link({ id: 8, kind: 'file', symbol: null, path: 'src/old.rs', missingAt: 5 }),
          ],
        }),
    });
    await openCode(userEvent.setup());

    const list = within(await screen.findByRole('list', { name: 'Linked code' }));
    const rows = list.getAllByRole('listitem');
    expect(rows[0]).toHaveTextContent('arches::build in src/lib.rs');
    expect(rows[0]).toHaveTextContent('Changed');
    expect(rows[1]).toHaveTextContent('src/old.rs');
    expect(rows[1]).toHaveTextContent('Gone');
  });

  it('finds a symbol and links it at the version of the entry', async () => {
    const sent: unknown[] = [];
    codeMapServer({
      [`GET ${DETAIL}`]: () => json(200, PROJECT_ENTRY),
      [`GET ${LINKS}`]: () => json(200, { items: [] }),
      [SYMBOLS_ROUTE]: () => answer({ symbols: [symbol()], more: false }),
      [`POST ${LINKS}`]: async (request) => {
        sent.push(await request.json());
        return json(201, { entry: { ...PROJECT_ENTRY, version: 4 }, link: link() });
      },
    });
    const user = userEvent.setup();
    await openCode(user);

    expect(await screen.findByText(/No code links yet/)).toBeInTheDocument();
    await user.type(screen.getByLabelText('Symbol name'), 'build');
    await user.click(screen.getByRole('button', { name: 'Find' }));
    await user.click(await screen.findByRole('button', { name: 'Link arches::build' }));

    await waitFor(() => {
      expect(sent).toEqual([
        {
          repositoryId: REPO.id,
          kind: 'symbol',
          path: 'src/lib.rs',
          symbol: 'arches::build',
          version: 3,
        },
      ]);
    });
  });

  it('links a file by its path', async () => {
    const sent: unknown[] = [];
    codeMapServer({
      [`GET ${DETAIL}`]: () => json(200, PROJECT_ENTRY),
      [`GET ${LINKS}`]: () => json(200, { items: [] }),
      [`POST ${LINKS}`]: async (request) => {
        sent.push(await request.json());
        return json(201, { entry: PROJECT_ENTRY, link: link({ kind: 'file', symbol: null }) });
      },
    });
    const user = userEvent.setup();
    await openCode(user);

    await user.click(await screen.findByRole('radio', { name: 'File' }));
    await user.type(screen.getByLabelText('Path in the repository'), 'src/main.rs');
    await user.click(screen.getByRole('button', { name: 'Link the file' }));

    await waitFor(() => {
      expect(sent).toEqual([
        { repositoryId: REPO.id, kind: 'file', path: 'src/main.rs', symbol: null, version: 3 },
      ]);
    });
  });

  it('removes a link at the version of the entry', async () => {
    const removed: string[] = [];
    codeMapServer({
      [`GET ${DETAIL}`]: () => json(200, PROJECT_ENTRY),
      [`GET ${LINKS}`]: () => json(200, { items: [link()] }),
      [`DELETE ${LINKS}/7`]: (request) => {
        removed.push(new URL(request.url).searchParams.get('version') ?? '');
        return json(200, PROJECT_ENTRY);
      },
    });
    const user = userEvent.setup();
    await openCode(user);

    await user.click(
      await screen.findByRole('button', { name: 'Remove the link to arches::build in src/lib.rs' }),
    );
    await waitFor(() => {
      expect(removed).toEqual(['3']);
    });
  });

  it('says that an entry of General takes no code links', async () => {
    codeMapServer({
      [`GET ${LINKS}`]: () => json(200, { items: [] }),
      [STATE_ROUTE]: () => mapOf(),
    });
    await openCode(userEvent.setup());
    expect(await screen.findByText(/Entries of General take no code links/)).toBeInTheDocument();
  });
});
