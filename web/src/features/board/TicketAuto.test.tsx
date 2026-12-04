import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { BOARD_ID, PROJECT_ID, boardServer, entry, ticket } from '../../test/boardServer';
import { configView, labelsView } from '../../test/dispatcherFixture';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';
import type { Ticket } from '../tickets/queries';
import { LABELS_FAILED_HINT, NO_AUTO_LABELS_HINT } from './AutoSwitch';
import { LABELS_UNREADABLE } from './useAutoLabels';

const KEY = 'ARC-0001';
const CONFIG = '/api/v1/dispatcher/config';
const CREATE = `POST /api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/tickets`;

function server(change: Partial<Ticket>, view = configView()) {
  const fake = boardServer({ entries: [entry(ticket(change))] });
  fake.api.set(`GET ${CONFIG}`, () => json(200, view));
  return fake;
}

async function openTicket() {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  return within(panel);
}

async function sent(requests: Request[]): Promise<unknown> {
  return requests.at(-1)?.clone().json();
}

describe('the Auto switch of a ticket', () => {
  it('shows a ticket with the opt-in label as Auto and one without as Manual', async () => {
    server({ labels: ['x', 'auto'] });
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    expect(toggle).toBeChecked();
  });

  it('saves the labels with the opt-in label added', async () => {
    const { api } = server({ labels: ['x'] });
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    expect(toggle).not.toBeChecked();
    await userEvent.click(toggle);

    await panel.findByText(/Version 2/);
    expect(await sent(api.requests(`PATCH /api/v1/tickets/${KEY}`))).toEqual({
      labels: ['x', 'auto'],
      version: 1,
    });
    expect(panel.getByRole('switch', { name: 'Auto' })).toBeChecked();
    expect(panel.getByRole('combobox', { name: 'Labels' })).toHaveValue('x, auto');
  });

  it('saves the labels without the opt-in label when it is switched off', async () => {
    const { api } = server({ labels: ['x', 'auto'] });
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    await userEvent.click(toggle);

    await panel.findByText(/Version 2/);
    expect(await sent(api.requests(`PATCH /api/v1/tickets/${KEY}`))).toEqual({
      labels: ['x'],
      version: 1,
    });
    expect(panel.getByRole('switch', { name: 'Auto' })).not.toBeChecked();
  });

  it('takes the opt-out label off when it is switched on', async () => {
    const { api } = server({ labels: ['manual', 'x'] });
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    await userEvent.click(toggle);

    await panel.findByText(/Version 2/);
    expect(await sent(api.requests(`PATCH /api/v1/tickets/${KEY}`))).toEqual({
      labels: ['x', 'auto'],
      version: 1,
    });
  });

  it('toggles the opt-out label when the configuration has no opt-in label', async () => {
    const { api } = server({ labels: ['x'] }, labelsView(null, 'manual'));
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    expect(toggle).toBeChecked();
    await userEvent.click(toggle);

    await panel.findByText(/Version 2/);
    expect(await sent(api.requests(`PATCH /api/v1/tickets/${KEY}`))).toEqual({
      labels: ['x', 'manual'],
      version: 1,
    });
    expect(panel.getByRole('switch', { name: 'Auto' })).not.toBeChecked();
  });

  it('stays on and disabled when neither label is configured, and says what to set', async () => {
    const { api } = server({ labels: ['x'] }, labelsView(null, null));
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeChecked();
    });
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription(NO_AUTO_LABELS_HINT);
    expect(NO_AUTO_LABELS_HINT).toMatch(/opt-in or opt-out label in the dispatcher settings/);
    await userEvent.click(toggle);
    expect(api.requests(`PATCH /api/v1/tickets/${KEY}`)).toHaveLength(0);
  });

  it('says why the switch is disabled when the configuration cannot be read', async () => {
    const { api } = server({ labels: ['x'] });
    api.set(`GET ${CONFIG}`, () => problem(500, 'internal', 'boom'));
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toHaveAccessibleDescription(LABELS_FAILED_HINT);
    });
    expect(toggle).toBeDisabled();
    expect(api.requests(`PATCH /api/v1/tickets/${KEY}`)).toHaveLength(0);
  });

  it('does not save while the configuration is not loaded', async () => {
    const hold = gate();
    const { api } = server({ labels: ['x'] });
    api.set(`GET ${CONFIG}`, async () => {
      await hold.opened;
      return json(200, configView());
    });
    renderApp('/board');
    const panel = await openTicket();
    const toggle = panel.getByRole('switch', { name: 'Auto' });
    expect(toggle).toBeDisabled();
    await userEvent.click(toggle);
    expect(api.requests(`PATCH /api/v1/tickets/${KEY}`)).toHaveLength(0);

    hold.open();
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
  });
});

function dialog() {
  return within(screen.getByRole('dialog', { name: /New ticket/ }));
}

async function openDialog() {
  await screen.findByText('Show the board');
  await userEvent.click(screen.getByRole('button', { name: 'New ticket' }));
  return dialog();
}

describe('the Auto switch of the new ticket dialog', () => {
  it('starts a new ticket as Manual: the labels carry no opt-in label', async () => {
    const { api } = server({});
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    expect(toggle).not.toBeChecked();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.type(form.getByRole('combobox', { name: 'Labels' }), 'web');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['web'] });
  });

  it('adds the opt-in label after the typed ones when the switch is on', async () => {
    const { api } = server({});
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    await userEvent.click(toggle);
    expect(toggle).toBeChecked();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.type(form.getByRole('combobox', { name: 'Labels' }), 'web');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['web', 'auto'] });
  });

  it('asks before it discards a ticket that only has the switch turned on', async () => {
    server({});
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    await userEvent.click(toggle);
    await userEvent.click(form.getByRole('button', { name: 'Cancel' }));
    expect(screen.getByRole('button', { name: 'Discard' })).toBeInTheDocument();
  });

  it('sends the opt-out label for a Manual ticket when there is no opt-in label', async () => {
    const { api } = server({}, labelsView(null, 'manual'));
    renderApp('/board');
    const form = await openDialog();
    await waitFor(() => {
      expect(form.getByRole('switch', { name: 'Auto' })).toBeEnabled();
    });
    expect(form.getByRole('switch', { name: 'Auto' })).not.toBeChecked();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['manual'] });
  });

  it('is disabled and says what to set when neither label is configured', async () => {
    const { api } = server({}, labelsView(null, null));
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeChecked();
    });
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription(NO_AUTO_LABELS_HINT);
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: [] });
  });

  it('waits for the configuration on Create and then follows the switch', async () => {
    const hold = gate();
    const { api } = server({}, labelsView(null, 'manual'));
    api.set(`GET ${CONFIG}`, async () => {
      await hold.opened;
      return json(200, labelsView(null, 'manual'));
    });
    renderApp('/board');
    const form = await openDialog();
    expect(form.getByRole('switch', { name: 'Auto' })).toBeDisabled();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.type(form.getByRole('combobox', { name: 'Labels' }), 'web');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));
    expect(api.requests(CREATE)).toHaveLength(0);

    hold.open();
    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['web', 'manual'] });
  });

  it('keeps a label typed before the configuration came as the switch says', async () => {
    const hold = gate();
    const { api } = server({});
    api.set(`GET ${CONFIG}`, async () => {
      await hold.opened;
      return json(200, configView());
    });
    renderApp('/board');
    const form = await openDialog();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.type(form.getByRole('combobox', { name: 'Labels' }), 'auto');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    hold.open();
    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['auto'] });
  });

  it('does not create the ticket when the configuration cannot be read', async () => {
    const { api } = server({});
    api.set(`GET ${CONFIG}`, () => problem(500, 'internal', 'boom'));
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toHaveAccessibleDescription(LABELS_FAILED_HINT);
    });
    expect(toggle).toBeDisabled();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    expect(await form.findByText(LABELS_UNREADABLE)).toBeInTheDocument();
    expect(api.requests(CREATE)).toHaveLength(0);
    expect(form.getByRole('button', { name: 'Create' })).toBeEnabled();
  });

  it('turns the switch on when the opt-in label is typed, and off when it is removed', async () => {
    const { api } = server({});
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    const labels = form.getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, 'web, auto');
    expect(toggle).toBeChecked();
    await userEvent.type(labels, ', manual');
    expect(toggle).not.toBeChecked();
    await userEvent.clear(labels);
    await userEvent.type(labels, 'web, auto');
    expect(toggle).toBeChecked();
    await userEvent.clear(labels);
    await userEvent.type(labels, 'web');
    expect(toggle).not.toBeChecked();
    await userEvent.type(labels, ', auto');
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['web', 'auto'] });
  });

  it('turns the switch back on when the opt-out label is deleted and the opt-in label is typed', async () => {
    const { api } = server({});
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    const labels = form.getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, 'auto, manual');
    expect(toggle).not.toBeChecked();
    await userEvent.keyboard('{Backspace}'.repeat('manual'.length));
    expect(labels).toHaveValue('auto, ');
    expect(toggle).toBeChecked();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['auto'] });
  });

  it('takes a typed label off that the switch contradicts', async () => {
    const { api } = server({});
    renderApp('/board');
    const form = await openDialog();
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    const labels = form.getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, 'web, manual');
    await userEvent.click(toggle);
    expect(toggle).toBeChecked();
    expect(labels).toHaveValue('web');
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    await screen.findByText('ARC-0002 created.');
    expect(await sent(api.requests(CREATE))).toMatchObject({ labels: ['web', 'auto'] });
  });
});

describe('the Auto icon on a card', () => {
  it('marks an Auto ticket and no other', async () => {
    const { api } = boardServer({
      entries: [
        entry(ticket({ number: 1, title: 'Runs alone', labels: ['auto'] })),
        entry(ticket({ number: 2, title: 'Waits for a person', labels: ['web'] })),
      ],
    });
    api.set(`GET ${CONFIG}`, () => json(200, configView()));
    renderApp('/board');
    const auto = (await screen.findByText('Runs alone')).closest('article');
    const manual = (await screen.findByText('Waits for a person')).closest('article');
    if (auto === null || manual === null) throw new Error('the cards are missing');

    expect(await within(auto).findByTitle('Runs on its own')).toHaveClass('card-auto');
    expect(within(manual).queryByTitle('Runs on its own')).not.toBeInTheDocument();
  });

  it('marks no card while the configuration is not loaded', async () => {
    const hold = gate();
    const { api } = boardServer({
      entries: [entry(ticket({ number: 1, title: 'Runs alone', labels: ['auto'] }))],
    });
    api.set(`GET ${CONFIG}`, async () => {
      await hold.opened;
      return json(200, configView());
    });
    renderApp('/board');
    const card = (await screen.findByText('Runs alone')).closest('article');
    if (card === null) throw new Error('the card is missing');
    expect(within(card).queryByTitle('Runs on its own')).not.toBeInTheDocument();
    hold.open();
    expect(await within(card).findByTitle('Runs on its own')).toBeInTheDocument();
  });
});
