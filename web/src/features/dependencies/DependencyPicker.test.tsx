import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { PROJECT_ID, boardServer, entry, ticket } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import type { Ticket, TicketChange } from '../tickets/queries';
import { CYCLE_REASON } from './picker';
import type { DependencyGraph } from './queries';

const KEY = 'ARC-0001';
const GRAPH = `/api/v1/projects/${PROJECT_ID}/dependency-graph`;

// ARC-1 needs ARC-2 and ARC-3 needs ARC-1: ARC-3 would close a cycle.
function server(own: Partial<Ticket> = {}) {
  const made = boardServer({
    entries: [
      entry(
        ticket({
          dependsOn: ['ARC-0002'],
          dependsOpen: ['ARC-0002'],
          dependents: ['ARC-0003'],
          ...own,
        }),
      ),
      entry(ticket({ number: 2, title: 'Serve the API', dependents: [KEY] })),
      entry(ticket({ number: 3, title: 'Write the docs', dependsOn: [KEY] })),
      entry(ticket({ number: 4, title: 'Ship it', status: 'done', column: 'done' })),
      entry(ticket({ number: 5, title: 'Theme the cards', status: 'planned', column: 'planned' })),
    ],
  });
  const graph: DependencyGraph = {
    nodes: [],
    edges: [
      { from: 'ARC-0002', to: KEY },
      { from: KEY, to: 'ARC-0003' },
    ],
    criticalPath: [],
    cycleEdges: [],
    hiddenWithoutEdges: 0,
    hiddenDone: 0,
  };
  made.api.set(`GET ${GRAPH}`, () => json(200, graph));
  const changes: TicketChange[] = [];
  made.api.set(`PATCH /api/v1/tickets/${KEY}`, async (request) => {
    const body = (await request.json()) as TicketChange & { version: number };
    changes.push(body);
    const item = made.entries.get(KEY);
    if (!item) return problem(404, 'ticket-not-found', 'gone');
    const dependsOn = [
      ...item.ticket.dependsOn.filter((key) => !(body.dependsOnRemove ?? []).includes(key)),
      ...(body.dependsOnAdd ?? []),
    ];
    item.ticket = { ...item.ticket, dependsOn, version: item.ticket.version + 1 };
    return json(200, { ticket: item.ticket, steps: [], history: [], comments: [] });
  });
  return { ...made, changes };
}

async function openPanel() {
  renderApp(`/board?ticket=${KEY}`);
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  return within(panel).findByRole('region', { name: 'Dependencies' });
}

describe('the dependency picker', () => {
  it('offers open board tickets by column, locks cycles and adds a pick', async () => {
    const { changes } = server();
    const section = await openPanel();
    await userEvent.click(within(section).getByRole('button', { name: '+ Dependency' }));
    const list = await within(section).findByRole('listbox', { name: 'Open tickets' });
    await within(list).findByRole('group', { name: 'Planned' });
    const options = within(list).getAllByRole('option');
    expect(options.map((option) => option.textContent)).toEqual([
      `ARC-0003Write the docs - ${CYCLE_REASON}`,
      'ARC-0005Theme the cards',
    ]);
    expect(options[0]).toHaveAttribute('aria-disabled', 'true');

    const field = within(section).getByRole('combobox', { name: 'Find a dependency' });
    expect(field).toHaveAttribute('aria-activedescendant', options[1]?.id);
    await userEvent.type(field, 'arc-5{Enter}');
    await waitFor(() => {
      expect(changes).toEqual([{ dependsOnAdd: ['ARC-0005'], version: 1 }]);
    });
    expect(await within(section).findByRole('button', { name: 'Remove ARC-0005' })).toBeVisible();
    expect(within(section).getByRole('button', { name: '+ Dependency' })).toHaveFocus();
  });

  it('adds a ticket of another board or project by its full key', async () => {
    const { changes } = server();
    const section = await openPanel();
    await userEvent.click(within(section).getByRole('button', { name: '+ Dependency' }));
    const field = await within(section).findByRole('combobox', { name: 'Find a dependency' });
    await userEvent.type(field, 'web-9');
    const typed = await within(section).findByRole('group', { name: 'By key' });
    expect(within(typed).getByRole('option')).toHaveTextContent('WEB-0009');
    await userEvent.keyboard('{Enter}');
    await waitFor(() => {
      expect(changes).toEqual([{ dependsOnAdd: ['WEB-0009'], version: 1 }]);
    });
  });

  it('never picks a locked ticket by click', async () => {
    const { changes } = server();
    const section = await openPanel();
    await userEvent.click(within(section).getByRole('button', { name: '+ Dependency' }));
    const locked = await within(section).findByRole('option', { name: /ARC-0003/ });
    await userEvent.click(locked);
    expect(changes).toEqual([]);
  });

  it('removes a dependency', async () => {
    const { changes } = server();
    const section = await openPanel();
    await userEvent.click(within(section).getByRole('button', { name: 'Remove ARC-0002' }));
    await waitFor(() => {
      expect(changes).toEqual([{ dependsOnRemove: ['ARC-0002'], version: 1 }]);
    });
    expect(within(section).getByText('nothing')).toBeInTheDocument();
  });

  it('closes on Escape and leaves the panel open', async () => {
    server();
    const section = await openPanel();
    await userEvent.click(within(section).getByRole('button', { name: '+ Dependency' }));
    await within(section).findByRole('combobox', { name: 'Find a dependency' });
    await userEvent.keyboard('{Escape}');
    expect(within(section).queryByRole('listbox')).not.toBeInTheDocument();
    expect(within(section).getByRole('button', { name: '+ Dependency' })).toHaveFocus();
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
  });

  it('shows the refusal of the daemon', async () => {
    const { api } = server();
    api.set(`PATCH /api/v1/tickets/${KEY}`, () =>
      problem(
        422,
        'dependency-cycle',
        'dependencies would run in a circle: ARC-0001 -> ARC-0005 -> ARC-0001',
      ),
    );
    const section = await openPanel();
    await userEvent.click(within(section).getByRole('button', { name: '+ Dependency' }));
    await userEvent.type(
      await within(section).findByRole('combobox', { name: 'Find a dependency' }),
      '5{Enter}',
    );
    expect(
      await screen.findByText(
        'dependencies would run in a circle: ARC-0001 -> ARC-0005 -> ARC-0001',
      ),
    ).toBeInTheDocument();
    expect(within(section).getByRole('listbox')).toBeInTheDocument();
  });

  it('leaves the dependencies of a finished ticket read only', async () => {
    server({ status: 'done', column: 'done' });
    const section = await openPanel();
    expect(within(section).getByRole('group', { name: 'Depends on' })).toHaveTextContent(
      'ARC-0002',
    );
    expect(within(section).queryByRole('button', { name: '+ Dependency' })).not.toBeInTheDocument();
    expect(within(section).queryByRole('button', { name: /^Remove/ })).not.toBeInTheDocument();
  });

  it('opens the graph of the ticket with its spec and board as other scopes', async () => {
    const { api } = server({ spec: '001-login' });
    const section = await openPanel();
    await userEvent.click(within(section).getByRole('button', { name: 'Show graph' }));
    const dialog = await screen.findByRole('dialog', { name: 'Dependencies' });
    const scopes = within(dialog).getByRole('group', { name: 'Scope' });
    expect(
      within(scopes)
        .getAllByRole('button')
        .map((button) => button.textContent),
    ).toEqual(['Ticket', 'Spec 001-login', 'Board']);
    await waitFor(() => {
      const asked = api.requests(`GET ${GRAPH}`).map((request) => new URL(request.url).search);
      expect(asked).toContain('?ticketKey=ARC-0001&includeDone=true');
    });
    await userEvent.click(within(scopes).getByRole('button', { name: 'Spec 001-login' }));
    await waitFor(() => {
      const asked = api.requests(`GET ${GRAPH}`).map((request) => new URL(request.url).search);
      expect(asked).toContain('?spec=001-login&includeDone=true');
    });
  });

  it('tells why a ticket in progress stays while dependencies are open', async () => {
    server({ status: 'in-progress', column: 'in-progress' });
    const section = await openPanel();
    expect(
      within(section).getByText(
        'Stays in In progress: Done waits until every dependency is finished.',
      ),
    ).toBeInTheDocument();
  });
});
