import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import type { Ticket } from '../tickets/queries';

const KEY = 'ARC-0001';
const BASE = `/api/v1/tickets/${KEY}`;
const HINT = 'Resolve the conflict first.';

function server() {
  return boardServer({
    entries: [entry(ticket({ description: 'Columns and cards', assignee: 'Ben' }))],
  });
}

async function openTicket() {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  return within(panel);
}

async function bodies(api: ReturnType<typeof server>['api'], route: string): Promise<unknown[]> {
  return Promise.all(api.requests(route).map((request) => request.clone().json()));
}

// Another client changes the ticket and the change feed tells this one.
async function changeElsewhere(
  fake: ReturnType<typeof server>,
  change: Partial<Ticket>,
  version: number,
) {
  fake.bumpElsewhere(KEY, change);
  act(() => {
    FakeEventSource.latest().emit('change', { seq: version, entity: 'ticket' });
  });
  await screen.findByText(new RegExp(`Version ${String(version)}`));
}

// The reads of the ticket fail until the returned function brings the daemon back.
function failReads(fake: ReturnType<typeof server>) {
  fake.api.set(`GET ${BASE}`, () => problem(500, 'internal', 'the daemon is down'));
  return () => {
    fake.api.set(`GET ${BASE}`, () => {
      const item = fake.entries.get(KEY);
      return item ? json(200, item) : problem(404, 'ticket-not-found', KEY);
    });
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 9, entity: 'ticket' });
    });
  };
}

const choice = () => screen.queryByRole('alertdialog', { name: 'Save conflict' });

async function openChoice() {
  return within(await screen.findByRole('alertdialog', { name: 'Save conflict' }));
}

async function typeTitle(panel: Awaited<ReturnType<typeof openTicket>>, text: string) {
  const title = panel.getByRole('textbox', { name: 'Title' });
  await userEvent.clear(title);
  await userEvent.type(title, text);
  return title;
}

describe('the conflict choice of the ticket panel', () => {
  it('shows the choice for a refused title save and keeps Keep mine off until the newer version is here', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    const restore = failReads(fake);

    const title = await typeTitle(panel, 'Mine{Enter}');
    const dialog = await openChoice();

    expect(
      dialog.getByText(/ARC-0001 changed in the meantime\. Nothing was overwritten\./),
    ).toBeVisible();
    expect(dialog.getByText(/Title not saved yet\./)).toBeVisible();
    expect(panel.queryByText(/save again to replace it/)).not.toBeInTheDocument();
    expect(panel.queryByText(/It is up to date now/)).not.toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Load current' })).toHaveFocus();
    expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeDisabled();
    expect(dialog.getByRole('status')).toHaveTextContent('Waiting for the newer version...');
    expect(title).toHaveValue('Mine');
    expect(panel.getByRole('status', { name: 'Ticket save state' })).toHaveTextContent(
      'Save failed',
    );

    restore();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    expect(dialog.queryByRole('status')).not.toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));

    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(choice()).not.toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([
      { title: 'Mine', version: 1 },
      { title: 'Mine', version: 2 },
    ]);
    expect(title).toHaveValue('Mine');
    expect(title).toHaveFocus();
  });

  it('opens the choice again when Keep mine meets a third version', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await typeTitle(panel, 'Mine{Enter}');
    const dialog = await openChoice();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    expect(await panel.findByText(/Version 2/)).toBeInTheDocument();

    fake.bumpElsewhere(KEY, { labels: ['again'] });
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));
    await waitFor(() => {
      expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(2);
    });

    expect(choice()).toBeInTheDocument();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));

    expect(await panel.findByText(/Version 4/)).toBeInTheDocument();
    expect(choice()).not.toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([
      { title: 'Mine', version: 1 },
      { title: 'Mine', version: 2 },
      { title: 'Mine', version: 3 },
    ]);
  });

  it('drops only the draft of the conflicting field on Load current', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const editor = await panel.findByRole('textbox', { name: 'Description' });
    await userEvent.type(editor, ' more');
    fake.bumpElsewhere(KEY, { title: 'Theirs' });

    await typeTitle(panel, 'Mine{Enter}');
    const dialog = await openChoice();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Load current' }));

    expect(choice()).not.toBeInTheDocument();
    expect(panel.getByRole('textbox', { name: 'Title' })).toHaveValue('Theirs');
    expect(panel.getByRole('textbox', { name: 'Title' })).toHaveFocus();
    expect(panel.getByRole('textbox', { name: 'Description' })).toHaveValue(
      'Columns and cards more',
    );
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(1);
  });

  it('shows the saved value of an inline property on Load current', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { assignee: 'Zed' });
    const assignee = panel.getByRole('combobox', { name: 'Assignee' });
    await userEvent.clear(assignee);
    await userEvent.type(assignee, 'Ann');
    await userEvent.tab();

    const dialog = await openChoice();
    expect(dialog.getByText(/Assignee not saved yet\./)).toBeVisible();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Load current' }));

    expect(choice()).not.toBeInTheDocument();
    expect(panel.getByRole('combobox', { name: 'Assignee' })).toHaveValue('Zed');
  });

  it('writes an inline property again on the newest version with Keep mine', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    const assignee = panel.getByRole('combobox', { name: 'Assignee' });
    await userEvent.clear(assignee);
    await userEvent.type(assignee, 'Ann');
    await userEvent.tab();

    const dialog = await openChoice();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));

    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([
      { assignee: 'Ann', version: 1 },
      { assignee: 'Ann', version: 2 },
    ]);
  });

  it('asks about a title the saved value of which changed while typing', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    const title = await typeTitle(panel, 'Mine');
    await changeElsewhere(fake, { title: 'Theirs' }, 2);
    expect(title).toHaveValue('Mine');

    await userEvent.type(title, '{Enter}');
    const dialog = await openChoice();
    expect(dialog.getByText(/Title not saved yet\./)).toBeVisible();
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
    expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();

    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));
    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([{ title: 'Mine', version: 2 }]);
    expect(title).toHaveValue('Mine');
  });

  it('does not ask again about a title that was typed on while the choice was open', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { title: 'Theirs' });
    const title = await typeTitle(panel, 'Mine{Enter}');
    const dialog = await openChoice();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.type(title, ' more');
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));
    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(title).toHaveValue('Mine more');

    await userEvent.type(title, '{Enter}');

    expect(choice()).not.toBeInTheDocument();
    expect(await panel.findByText(/Version 4/)).toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([
      { title: 'Mine', version: 1 },
      { title: 'Mine', version: 2 },
      { title: 'Mine more', version: 3 },
    ]);
  });

  it('does not ask again about an inline property that was typed on while the choice was open', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { assignee: 'Zed' });
    const assignee = panel.getByRole('combobox', { name: 'Assignee' });
    await userEvent.clear(assignee);
    await userEvent.type(assignee, 'Ann');
    await userEvent.tab();
    const dialog = await openChoice();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.type(assignee, ' Lee');
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));
    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(assignee).toHaveValue('Ann Lee');

    await userEvent.type(assignee, '{Enter}');

    expect(choice()).not.toBeInTheDocument();
    expect(await panel.findByText(/Version 4/)).toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([
      { assignee: 'Ann', version: 1 },
      { assignee: 'Ann', version: 2 },
      { assignee: 'Ann Lee', version: 3 },
    ]);
  });

  it('asks about a text the saved value of which changed while typing and leaves the editor on Keep mine', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const editor = await panel.findByRole('textbox', { name: 'Description' });
    await userEvent.clear(editor);
    await userEvent.type(editor, 'Mine');
    await changeElsewhere(fake, { description: 'Theirs' }, 2);
    expect(editor).toHaveValue('Mine');

    await userEvent.click(panel.getByRole('button', { name: /Save/ }));
    const dialog = await openChoice();
    expect(dialog.getByText(/Description not saved yet\./)).toBeVisible();
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
    expect(panel.getByRole('textbox', { name: 'Description' })).toHaveValue('Mine');

    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));
    expect(await panel.findByText('Mine')).toBeInTheDocument();
    expect(panel.queryByRole('textbox', { name: 'Description' })).not.toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Edit' })).toHaveFocus();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([{ description: 'Mine', version: 2 }]);
  });

  it('keeps editing the text typed while the choice was open on Keep mine', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const editor = await panel.findByRole('textbox', { name: 'Description' });
    await userEvent.clear(editor);
    await userEvent.type(editor, 'Mine');
    await changeElsewhere(fake, { description: 'Theirs' }, 2);
    await userEvent.click(panel.getByRole('button', { name: /Save/ }));
    const dialog = await openChoice();

    await userEvent.type(editor, ' and more');
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));

    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(choice()).not.toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([{ description: 'Mine', version: 2 }]);
    expect(panel.getByRole('textbox', { name: 'Description' })).toHaveValue('Mine and more');

    await userEvent.click(panel.getByRole('button', { name: /Save/ }));
    expect(choice()).not.toBeInTheDocument();
    expect(await panel.findByRole('button', { name: 'Edit' })).toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([
      { description: 'Mine', version: 2 },
      { description: 'Mine and more', version: 3 },
    ]);
  });

  it('leaves the editor with the saved text on Load current of a refused text save', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const editor = await panel.findByRole('textbox', { name: 'Description' });
    await userEvent.clear(editor);
    await userEvent.type(editor, 'Mine');
    fake.bumpElsewhere(KEY, { description: 'Theirs' });

    await userEvent.keyboard('{Control>}{Enter}{/Control}');
    const dialog = await openChoice();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Load current' }));

    expect(await panel.findByText('Theirs')).toBeInTheDocument();
    expect(panel.queryByRole('textbox', { name: 'Description' })).not.toBeInTheDocument();
    expect(choice()).not.toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Edit' })).toHaveFocus();
  });

  it('retries a refused move with Keep mine', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Planned');

    const dialog = await openChoice();
    expect(dialog.getByText(/Status not saved yet\./)).toBeVisible();
    expect(screen.queryByText(`${KEY} moved to Planned`)).not.toBeInTheDocument();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));

    expect(await screen.findByText(`${KEY} moved to Planned`)).toBeInTheDocument();
    expect(choice()).not.toBeInTheDocument();
    expect(await bodies(fake.api, `POST ${BASE}/move`)).toEqual([
      { status: 'planned', version: 1 },
      { status: 'planned', version: 2 },
    ]);
    expect(panel.getByRole('combobox', { name: 'Status' })).toHaveTextContent('Planned');
  });

  it('sends the acceptance again when a move to done is refused', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Done');
    const asking = screen.getByRole('dialog', { name: /How can one tell/ });
    await userEvent.type(within(asking).getByRole('textbox', { name: 'Acceptance' }), 'It renders');
    await userEvent.click(within(asking).getByRole('button', { name: 'Move to done' }));

    const dialog = await openChoice();
    expect(dialog.getByText(/Status, Acceptance not saved yet\./)).toBeVisible();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));

    expect(await screen.findByText(new RegExp(`${KEY} moved to Done`))).toBeInTheDocument();
    expect(await bodies(fake.api, `POST ${BASE}/move`)).toEqual([
      { status: 'done', acceptance: 'It renders', version: 1 },
      { status: 'done', acceptance: 'It renders', version: 2 },
    ]);
  });

  it('refuses other changes with a hint while the choice is open', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await typeTitle(panel, 'Mine{Enter}');
    const dialog = await openChoice();
    expect(screen.queryByText(HINT)).not.toBeInTheDocument();

    const assignee = panel.getByRole('combobox', { name: 'Assignee' });
    await userEvent.clear(assignee);
    await userEvent.type(assignee, 'Ann{Enter}');
    expect(await screen.findByText(HINT)).toHaveAttribute('role', 'status');
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(1);

    await userEvent.click(panel.getByRole('combobox', { name: 'Status' }));
    expect(fake.api.requests(`POST ${BASE}/move`)).toHaveLength(0);
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Load current' })).toBeEnabled();
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Load current' }));
    expect(screen.queryByText(HINT)).not.toBeInTheDocument();
  });

  it('does not touch the panel on Escape inside the choice', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await typeTitle(panel, 'Mine{Enter}');
    const dialog = await openChoice();
    expect(dialog.getByRole('button', { name: 'Load current' })).toHaveFocus();

    await userEvent.keyboard('{Escape}');

    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(choice()).toBeInTheDocument();
    expect(screen.queryByRole('alertdialog', { name: 'Leave without saving?' })).toBeNull();
  });

  it('asks before the panel closes with a change that is not saved', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await typeTitle(panel, 'Mine{Enter}');
    await openChoice();

    await userEvent.click(panel.getByRole('button', { name: 'Close' }));

    expect(screen.getByRole('alertdialog', { name: 'Leave without saving?' })).toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Stay' }));
    expect(choice()).toBeInTheDocument();
  });

  it('keeps the draft when the ticket changes elsewhere while the choice is open', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    const title = await typeTitle(panel, 'Mine{Enter}');
    const dialog = await openChoice();
    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });

    await changeElsewhere(fake, { title: 'Theirs' }, 3);

    expect(title).toHaveValue('Mine');
    expect(choice()).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Keep mine' }));
    expect(await panel.findByText(/Version 4/)).toBeInTheDocument();
    expect(await bodies(fake.api, `PATCH ${BASE}`)).toEqual([
      { title: 'Mine', version: 1 },
      { title: 'Mine', version: 3 },
    ]);
  });
});
