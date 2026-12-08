import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { BOARD_ID, PROJECT_ID, board, boardServer, entry, ticket } from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { json, problem } from '../../test/fakeApi';
import { BRANCHES, knownValueRoutes } from '../../test/knownValues';
import { renderApp } from '../../test/renderApp';
import type { Ticket } from '../tickets/queries';

const KEY = 'ARC-0001';
const BASE = `/api/v1/tickets/${KEY}`;
const BRANCH_ROUTE = `/api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/branches`;
const REPOSITORY_ID = '0190a0b0-0000-7000-8000-0000000000d1';

function server(change: Partial<Ticket> = {}, withRepository = true) {
  const fake = boardServer({
    boards: [withRepository ? board({ repositoryId: REPOSITORY_ID }) : board()],
    entries: [entry(ticket(change))],
  });
  for (const [route, handler] of Object.entries(knownValueRoutes())) fake.api.set(route, handler);
  return fake;
}

// The daemon creates `release/3` from origin and lists it from then on.
function creating(fake: ReturnType<typeof server>) {
  let items = [...BRANCHES];
  fake.api.set(`GET ${BRANCH_ROUTE}`, () => json(200, { items }));
  fake.api.set(`POST ${BRANCH_ROUTE}`, async (request) => {
    const body = (await request.json()) as { name: string };
    items = [...items, body.name];
    return json(201, { name: body.name, created: true, from: `origin/${body.name}` });
  });
}

async function openTicket() {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  return within(panel);
}

async function lastBody(requests: Request[]): Promise<unknown> {
  return requests.at(-1)?.clone().json();
}

async function typeBranch(panel: Awaited<ReturnType<typeof openTicket>>, text: string) {
  await userEvent.type(panel.getByRole('combobox', { name: 'Target branch' }), text);
}

describe('Create branch from the ticket panel', () => {
  it('offers the button for a name the repository does not have', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, ' release/3 ');

    expect(await panel.findByRole('button', { name: 'Create branch' })).toBeInTheDocument();
  });

  it('offers no button for a branch of the repository', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    await waitFor(() => {
      expect(api.requests(`GET ${BRANCH_ROUTE}`)).toHaveLength(1);
    });
    await typeBranch(panel, 'develop');

    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
    await typeBranch(panel, '2');
    expect(await panel.findByRole('button', { name: 'Create branch' })).toBeInTheDocument();
  });

  it('offers no button for the saved value, a blank draft or a ticket that started', async () => {
    server({ targetBranch: 'release/9' });
    renderApp('/board');
    const panel = await openTicket();
    const field = panel.getByRole('combobox', { name: 'Target branch' });
    expect(field).toHaveValue('release/9');
    await userEvent.clear(field);
    await userEvent.type(field, '   ');

    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
    await userEvent.type(field, 'x');
    expect(await panel.findByRole('button', { name: 'Create branch' })).toBeInTheDocument();
    await userEvent.clear(field);
    await userEvent.type(field, 'release/9');
    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
  });

  it('shows no button on a started ticket', async () => {
    server({ targetBranch: 'release/9', branch: 'ticket/ARC-0001-show-the-board' });
    renderApp('/board');
    const panel = await openTicket();

    expect(panel.getByRole('combobox', { name: 'Target branch' })).toHaveAttribute('readonly');
    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
  });

  it('offers no button on a board without a repository', async () => {
    server({}, false);
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.tab();

    await panel.findByText(/Version 2/);
    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
  });

  it('creates the trimmed name, saves it as target branch and says so', async () => {
    const fake = server();
    creating(fake);
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, ' release/3 ');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));

    const dialog = await screen.findByRole('alertdialog', { name: 'Create branch release/3?' });
    expect(dialog).toHaveTextContent('Nothing is pushed.');
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
    await userEvent.click(within(dialog).getByRole('button', { name: 'Create' }));

    await panel.findByText(/Version 2/);
    expect(await lastBody(fake.api.requests(`POST ${BRANCH_ROUTE}`))).toEqual({
      name: 'release/3',
    });
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(1);
    expect(await lastBody(fake.api.requests(`PATCH ${BASE}`))).toEqual({
      targetBranch: 'release/3',
      version: 1,
    });
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(
      await screen.findByText('Branch release/3 created from origin/release/3.'),
    ).toBeInTheDocument();
    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
  });

  it('says so when the branch existed already', async () => {
    const fake = server();
    fake.api.set(`POST ${BRANCH_ROUTE}`, () =>
      json(200, { name: 'release/3', created: false, from: null }),
    );
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Create' }));

    expect(await screen.findByText('Branch release/3 exists already.')).toBeInTheDocument();
    await panel.findByText(/Version 2/);
  });

  it('reads the branches again after a create', async () => {
    const fake = server();
    creating(fake);
    renderApp('/board');
    const panel = await openTicket();
    await waitFor(() => {
      expect(fake.api.requests(`GET ${BRANCH_ROUTE}`)).toHaveLength(1);
    });
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Create' }));

    await waitFor(() => {
      expect(fake.api.requests(`GET ${BRANCH_ROUTE}`)).toHaveLength(2);
    });
  });

  it('keeps the unknown name unsaved on the way to the button', async () => {
    const fake = server();
    creating(fake);
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    const button = await panel.findByRole('button', { name: 'Create branch' });
    await userEvent.tab();

    expect(button).toHaveFocus();
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
    await userEvent.keyboard('{Enter}');
    expect(await screen.findByRole('alertdialog')).toBeInTheDocument();
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
  });

  it('keeps the dialog and shows the message when git refuses', async () => {
    const fake = server();
    fake.api.set(`POST ${BRANCH_ROUTE}`, () =>
      problem(422, 'branch-case-clash', 'branch Release/3 exists already in another case'),
    );
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    const dialog = await screen.findByRole('alertdialog');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Create' }));

    expect(await within(dialog).findByRole('alert')).toHaveTextContent(
      'branch Release/3 exists already in another case',
    );
    expect(screen.getByRole('alertdialog')).toBeInTheDocument();
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
  });

  it('closes on Cancel and on Escape without a request', async () => {
    const fake = server();
    creating(fake);
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Cancel' }),
    );
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();

    await userEvent.click(panel.getByRole('button', { name: 'Create branch' }));
    await screen.findByRole('alertdialog');
    await userEvent.keyboard('{Escape}');

    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(fake.api.requests(`POST ${BRANCH_ROUTE}`)).toHaveLength(0);
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
    expect(panel.getByRole('combobox', { name: 'Target branch' })).toHaveValue('release/3');
  });

  it('keeps the focus in the field when the button is pressed', async () => {
    const fake = server();
    creating(fake);
    renderApp('/board');
    const panel = await openTicket();
    const field = panel.getByRole('combobox', { name: 'Target branch' });
    await typeBranch(panel, 'release/3');
    const button = await panel.findByRole('button', { name: 'Create branch' });
    await userEvent.pointer({ keys: '[MouseLeft>]', target: button });

    expect(field).toHaveFocus();
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
  });

  it('shows a missing checkout in the dialog', async () => {
    const fake = server();
    fake.api.set(`POST ${BRANCH_ROUTE}`, () =>
      problem(422, 'checkout-missing', 'the repository of board Main has no checkout here'),
    );
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    const dialog = await screen.findByRole('alertdialog');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Create' }));

    expect(await within(dialog).findByRole('alert')).toHaveTextContent('has no checkout here');
  });

  it('saves the draft when the field is left after Cancel', async () => {
    const fake = server();
    creating(fake);
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Cancel' }),
    );
    expect(panel.getByRole('combobox', { name: 'Target branch' })).toHaveFocus();
    await userEvent.click(panel.getByRole('textbox', { name: 'Title' }));

    await panel.findByText(/Version 2/);
    expect(await lastBody(fake.api.requests(`PATCH ${BASE}`))).toEqual({
      targetBranch: 'release/3',
      version: 1,
    });
  });

  it('hides the button once a blur saved the name', async () => {
    const fake = server();
    creating(fake);
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await panel.findByRole('button', { name: 'Create branch' });
    await userEvent.click(panel.getByRole('textbox', { name: 'Title' }));

    await panel.findByText(/Version 2/);
    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
  });

  it('offers no button while the branches load', async () => {
    const fake = server();
    fake.api.set(`GET ${BRANCH_ROUTE}`, () => new Promise<Response>(() => undefined));
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');

    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
  });

  it('offers no button once the ticket started under a typed name', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await panel.findByRole('button', { name: 'Create branch' });
    fake.bumpElsewhere(KEY, { branch: 'ticket/ARC-0001-show-the-board' });
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 1, entity: 'ticket' });
    });

    await panel.findByText(/Version 2/);
    expect(panel.getByRole('combobox', { name: 'Target branch' })).toHaveValue('release/3');
    expect(panel.queryByRole('button', { name: 'Create branch' })).not.toBeInTheDocument();
  });

  it('saves on the version the ticket has when the branch is made', async () => {
    const fake = server();
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    fake.api.set(`POST ${BRANCH_ROUTE}`, async () => {
      await gate;
      return json(201, { name: 'release/3', created: true, from: 'main' });
    });
    renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Create' }));
    await waitFor(() => {
      expect(fake.api.requests(`POST ${BRANCH_ROUTE}`)).toHaveLength(1);
    });
    fake.bumpElsewhere(KEY, { priority: 'high' });
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 1, entity: 'ticket' });
    });
    await screen.findByText(/Version 2/);
    release();

    await waitFor(() => {
      expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(1);
    });
    expect(await lastBody(fake.api.requests(`PATCH ${BASE}`))).toEqual({
      targetBranch: 'release/3',
      version: 2,
    });
  });

  it('closes the dialog when the panel shows another ticket', async () => {
    const fake = server();
    creating(fake);
    const { router } = renderApp('/board');
    const panel = await openTicket();
    await typeBranch(panel, 'release/3');
    await userEvent.click(await panel.findByRole('button', { name: 'Create branch' }));
    await screen.findByRole('alertdialog');
    await act(() => router.navigate('/board?ticket=ARC-0002'));

    await screen.findByRole('dialog', { name: 'Ticket ARC-0002' });
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });
});
