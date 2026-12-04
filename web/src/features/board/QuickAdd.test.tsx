import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { labelsView } from '../../test/dispatcherFixture';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { LABELS_UNREADABLE } from './useAutoLabels';

const CREATE =
  'POST /api/v1/projects/0190a0b0-0000-7000-8000-000000000001/boards/0190a0b0-0000-7000-8000-0000000000b1/tickets';

async function open(name: string) {
  const column = await screen.findByRole('region', { name });
  await userEvent.click(within(column).getByRole('button', { name: `Add ticket to ${name}` }));
  return { column, input: within(column).getByRole('textbox', { name: `New ticket in ${name}` }) };
}

describe('quick add', () => {
  it('creates in the column status on Enter and stays open for the next one', async () => {
    const user = userEvent.setup();
    boardServer();
    renderApp('/board');
    const { column, input } = await open('Planned');
    expect(input).toHaveFocus();
    await user.type(input, 'First idea{Enter}');
    expect(await within(column).findByText('First idea')).toBeInTheDocument();
    expect(input).toHaveValue('');
    expect(input).toHaveFocus();
    await user.type(input, 'Second idea{Enter}');
    expect(await within(column).findByText('Second idea')).toBeInTheDocument();
    expect(within(column).getByText('2')).toBeInTheDocument();
  });

  it('creates a Manual ticket: with the opt-in label set the body has no labels', async () => {
    const user = userEvent.setup();
    const { api } = boardServer();
    renderApp('/board');
    const { column, input } = await open('Backlog');
    await user.type(input, 'First idea{Enter}');
    await within(column).findByText('First idea');
    const [request] = api.requests(CREATE);
    expect(await request?.clone().json()).toEqual({ title: 'First idea', status: 'backlog' });
  });

  it('adds the opt-out label to a new ticket when there is no opt-in label', async () => {
    const user = userEvent.setup();
    const { api } = boardServer();
    api.set('GET /api/v1/dispatcher/config', () => json(200, labelsView(null, 'manual')));
    renderApp('/board');
    const { column, input } = await open('Backlog');
    await user.type(input, 'First idea{Enter}');
    await within(column).findByText('First idea');
    const [request] = api.requests(CREATE);
    expect(await request?.clone().json()).toEqual({
      title: 'First idea',
      status: 'backlog',
      labels: ['manual'],
    });
  });

  it('adds nothing when neither label is configured', async () => {
    const user = userEvent.setup();
    const { api } = boardServer();
    api.set('GET /api/v1/dispatcher/config', () => json(200, labelsView(null, null)));
    renderApp('/board');
    const { column, input } = await open('Backlog');
    await user.type(input, 'First idea{Enter}');
    await within(column).findByText('First idea');
    const [request] = api.requests(CREATE);
    expect(await request?.clone().json()).toEqual({ title: 'First idea', status: 'backlog' });
  });

  it('creates nothing and says so when the configuration cannot be read', async () => {
    const user = userEvent.setup();
    const { api } = boardServer();
    api.set('GET /api/v1/dispatcher/config', () => problem(500, 'internal', 'boom'));
    renderApp('/board');
    const { column, input } = await open('Backlog');
    await user.type(input, 'First idea{Enter}');
    expect(await within(column).findByText(LABELS_UNREADABLE)).toBeInTheDocument();
    expect(api.requests(CREATE)).toHaveLength(0);
    expect(input).toHaveValue('First idea');
  });

  it('names a created ticket in a toast that opens it', async () => {
    const user = userEvent.setup();
    boardServer();
    renderApp('/board');
    const { input } = await open('Planned');
    await user.type(input, 'First idea{Enter}');
    const toast = await screen.findByText(/^ARC-\d+ created$/);
    const key = toast.textContent.replace(' created', '');
    await user.click(screen.getByRole('button', { name: 'Open' }));
    expect(await screen.findByRole('dialog', { name: `Ticket ${key}` })).toBeInTheDocument();
  });

  it('offers no add button where a ticket cannot start', async () => {
    boardServer();
    renderApp('/board');
    for (const name of ['Waiting', 'In planning', 'In progress', 'Blocked', 'Done', 'Not needed']) {
      const column = await screen.findByRole('region', { name });
      expect(within(column).queryByRole('button', { name: /^Add ticket/ })).toBeNull();
    }
    const backlog = await screen.findByRole('region', { name: 'Backlog' });
    expect(within(backlog).getByRole('button', { name: 'Add ticket to Backlog' })).toBeVisible();
  });

  it('closes on Escape and on blur with no text, and keeps typed text on blur', async () => {
    const user = userEvent.setup();
    boardServer();
    renderApp('/board');
    const { column } = await open('Backlog');
    await user.keyboard('{Escape}');
    expect(within(column).queryByRole('textbox')).toBeNull();

    await open('Backlog');
    await user.tab({ shift: true });
    await waitFor(() => {
      expect(within(column).queryByRole('textbox')).toBeNull();
    });

    const typed = (await open('Backlog')).input;
    await user.type(typed, 'Keep me');
    await user.click(document.body);
    expect(within(column).getByRole('textbox')).toHaveValue('Keep me');
  });

  it('shows an API problem under the input and keeps the text', async () => {
    const user = userEvent.setup();
    const { api } = boardServer({ entries: [entry(ticket({ title: 'Taken' }))] });
    renderApp('/board');
    const { column, input } = await open('Backlog');
    await user.type(input, 'Taken{Enter}');
    expect(await within(column).findByText(/already exists: ARC-0001/)).toBeInTheDocument();
    expect(input).toHaveValue('Taken');

    api.set(CREATE, () =>
      problem(422, 'validation', 'bad', [{ field: 'title', message: 'Title is too long.' }]),
    );
    await user.type(input, '!{Enter}');
    expect(await within(column).findByText('Title is too long.')).toBeInTheDocument();
    expect(input).toHaveValue('Taken!');
    expect(input).toHaveAttribute('aria-invalid', 'true');
  });

  it('opens the full dialog with the title and status on Shift+Enter and More', async () => {
    const user = userEvent.setup();
    const { api } = boardServer();
    let sent: unknown;
    api.set(CREATE, async (request) => {
      sent = await request.json();
      return problem(422, 'validation', 'stop');
    });
    renderApp('/board');
    const { column, input } = await open('Planned');
    await user.type(input, 'Needs detail{Shift>}{Enter}{/Shift}');
    const dialog = await screen.findByRole('dialog', { name: /New ticket/ });
    expect(within(dialog).getByRole('textbox', { name: 'Title' })).toHaveValue('Needs detail');
    expect(within(column).queryByRole('textbox')).toBeNull();
    await user.click(within(dialog).getByRole('button', { name: 'Create' }));
    await waitFor(() => {
      expect(sent).toMatchObject({ title: 'Needs detail', status: 'planned' });
    });
  });

  it('names a created ticket the filter hides and shows it again on request', async () => {
    const user = userEvent.setup();
    boardServer({ entries: [entry(ticket({ title: 'Fix login' }))] });
    const { router } = renderApp('/board?q=login');
    const { input } = await open('Backlog');
    await user.type(input, 'Write docs{Enter}');
    expect(await screen.findByText('ARC-0002 created - hidden by filter')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Show' }));
    expect(router.state.location.search).toBe('');
    expect(await screen.findByText('Write docs')).toBeInTheDocument();
  });
});
