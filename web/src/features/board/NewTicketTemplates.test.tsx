import { render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { AppProviders } from '../../app/providers';
import { createQueryClient } from '../../app/queryClient';
import { BOARD_ID, PROJECT_ID, board, boardServer, entry, ticket } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { choose } from '../../test/select';
import { ticketTemplatesQuery, type TicketTemplate } from '../templates/queries';
import { NewTicketDialog } from './NewTicketDialog';

const CREATE = `POST /api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/tickets`;
const TEMPLATES = `GET /api/v1/projects/${PROJECT_ID}/ticket-templates`;

const BUG: TicketTemplate = {
  name: 'Bug',
  description: '## What happens\n',
  acceptance: '- The bug is gone',
  labels: ['bug', 'fix'],
  priority: 'high',
};

const FEATURE: TicketTemplate = {
  name: 'Feature',
  description: '## Goal\n',
  acceptance: '- Tests cover it',
  labels: ['feature'],
  priority: null,
};

async function open(items: TicketTemplate[] | 'failed', onClose = vi.fn()) {
  const { api } = boardServer({ entries: [entry(ticket())] });
  api.set(TEMPLATES, () =>
    items === 'failed' ? problem(500, 'internal', 'broken') : json(200, { items, version: 0 }),
  );
  const queryClient = createQueryClient({ retry: false });
  render(
    <AppProviders queryClient={queryClient}>
      <NewTicketDialog board={board()} onClose={onClose} onCreated={vi.fn()} />
    </AppProviders>,
  );
  const form = within(await screen.findByRole('dialog', { name: /New ticket/ }));
  await vi.waitFor(() => {
    expect(api.requests(TEMPLATES)).toHaveLength(1);
  });
  return { api, form, onClose, queryClient };
}

async function pick(name: string) {
  await choose(await screen.findByRole('combobox', { name: 'Template' }), name);
}

async function created(api: Awaited<ReturnType<typeof open>>['api']) {
  await vi.waitFor(() => {
    expect(api.requests(CREATE)).toHaveLength(1);
  });
  return (await api.requests(CREATE)[0]?.clone().json()) as Record<string, unknown>;
}

describe('the template select of the New ticket dialog', () => {
  it('fills description, acceptance, labels and priority and sends them', async () => {
    const { api, form } = await open([BUG, FEATURE]);
    await pick('Bug');

    expect(form.getByRole('textbox', { name: 'Description' })).toHaveValue(BUG.description);
    expect(form.getByRole('textbox', { name: 'Acceptance' })).toHaveValue(BUG.acceptance);
    expect(form.getByRole('combobox', { name: 'Labels' })).toHaveValue('bug, fix');
    expect(form.getByRole('combobox', { name: 'Priority' })).toHaveTextContent('High');

    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Crash');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));
    expect(await created(api)).toMatchObject({
      title: 'Crash',
      description: BUG.description,
      acceptance: BUG.acceptance,
      labels: expect.arrayContaining(['bug', 'fix']) as string[],
      priority: 'high',
    });
    expect(await created(api)).not.toHaveProperty('template');
  });

  it('keeps a typed description and fills the empty acceptance', async () => {
    const { form } = await open([BUG, FEATURE]);
    await userEvent.type(form.getByRole('textbox', { name: 'Description' }), 'mine');
    await pick('Bug');

    expect(form.getByRole('textbox', { name: 'Description' })).toHaveValue('mine');
    expect(form.getByRole('textbox', { name: 'Acceptance' })).toHaveValue(BUG.acceptance);
  });

  it('moves the fields still holding the old values and keeps an edited one', async () => {
    const { form } = await open([BUG, FEATURE]);
    await pick('Bug');
    await userEvent.type(form.getByRole('textbox', { name: 'Acceptance' }), ' and more');
    await pick('Feature');

    expect(form.getByRole('textbox', { name: 'Description' })).toHaveValue(FEATURE.description);
    expect(form.getByRole('textbox', { name: 'Acceptance' })).toHaveValue(
      `${BUG.acceptance} and more`,
    );
    expect(form.getByRole('combobox', { name: 'Labels' })).toHaveValue('feature');
    expect(form.getByRole('combobox', { name: 'Priority' })).toHaveTextContent('Normal');
  });

  it('keeps a priority changed after the template', async () => {
    const { form } = await open([BUG, FEATURE]);
    await pick('Bug');
    await choose(form.getByRole('combobox', { name: 'Priority' }), 'Urgent');
    await pick('Feature');

    expect(form.getByRole('combobox', { name: 'Priority' })).toHaveTextContent('Urgent');
  });

  it('empties the untouched fields for No template', async () => {
    const { form } = await open([BUG, FEATURE]);
    await pick('Bug');
    await userEvent.type(form.getByRole('textbox', { name: 'Description' }), ' typed');
    await pick('No template');

    expect(form.getByRole('textbox', { name: 'Description' })).toHaveValue(
      `${BUG.description} typed`,
    );
    expect(form.getByRole('textbox', { name: 'Acceptance' })).toHaveValue('');
    expect(form.getByRole('combobox', { name: 'Labels' })).toHaveValue('');
    expect(form.getByRole('combobox', { name: 'Priority' })).toHaveTextContent('Normal');
  });

  it('closes without asking after a pick and asks after typed input', async () => {
    const { form, onClose } = await open([BUG]);
    await pick('Bug');
    await userEvent.click(form.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();

    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'x');
    await userEvent.click(form.getByRole('button', { name: 'Cancel' }));
    expect(await screen.findByRole('alertdialog', { name: 'Discard input' })).toBeInTheDocument();
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('asks after an edit of a field filled by the template', async () => {
    const { form, onClose } = await open([BUG]);
    await pick('Bug');
    await userEvent.type(form.getByRole('textbox', { name: 'Acceptance' }), '!');
    await userEvent.click(form.getByRole('button', { name: 'Cancel' }));
    expect(await screen.findByRole('alertdialog', { name: 'Discard input' })).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
  });

  it.each([
    ['no templates', [] as TicketTemplate[]],
    ['a failed load', 'failed' as const],
  ])('shows no select for %s and still creates', async (_name, items) => {
    const { api, form } = await open(items);
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Plain');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));
    expect(await created(api)).toMatchObject({ title: 'Plain', priority: 'normal' });
    expect(screen.queryByRole('combobox', { name: 'Template' })).not.toBeInTheDocument();
  });

  it('turns Auto on for a template label equal to the opt-in label', async () => {
    const { form, onClose } = await open([{ ...FEATURE, labels: ['auto'] }]);
    const toggle = form.getByRole('switch', { name: 'Auto' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    expect(toggle).not.toBeChecked();
    await pick('Feature');
    expect(toggle).toBeChecked();

    await userEvent.click(form.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('focuses the title when the templates are already cached', async () => {
    const { api } = boardServer({ entries: [entry(ticket())] });
    const queryClient = createQueryClient({ retry: false });
    queryClient.setQueryData(ticketTemplatesQuery(PROJECT_ID).queryKey, {
      items: [BUG],
      version: 0,
    });
    render(
      <AppProviders queryClient={queryClient}>
        <NewTicketDialog board={board()} onClose={vi.fn()} onCreated={vi.fn()} />
      </AppProviders>,
    );
    expect(await screen.findByRole('combobox', { name: 'Template' })).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Title' })).toHaveFocus();
    expect(api.requests(TEMPLATES)).toHaveLength(0);
  });

  it('still clears the fields for No template when the applied template left the list', async () => {
    const { form, queryClient } = await open([BUG, FEATURE]);
    await pick('Bug');
    queryClient.setQueryData(ticketTemplatesQuery(PROJECT_ID).queryKey, {
      items: [FEATURE],
      version: 1,
    });
    const select = await screen.findByRole('combobox', { name: 'Template' });
    await waitFor(() => {
      expect(select).toHaveTextContent('Bug');
    });
    await pick('No template');

    expect(form.getByRole('textbox', { name: 'Acceptance' })).toHaveValue('');
    expect(form.getByRole('textbox', { name: 'Description' })).toHaveValue('');
    expect(form.getByRole('combobox', { name: 'Labels' })).toHaveValue('');
  });
});
