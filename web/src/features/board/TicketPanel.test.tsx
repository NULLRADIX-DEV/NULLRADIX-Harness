import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import {
  BOARD_ID,
  PROJECT_ID,
  USER_ID,
  boardServer,
  entry,
  step,
  stepId,
  ticket,
} from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { choose } from '../../test/select';
import { json, problem } from '../../test/fakeApi';
import { knownValueRoutes, optionNames } from '../../test/knownValues';
import { KNOWN_VALUES_PROBLEM } from '../knownValues/queries';
import { renderApp } from '../../test/renderApp';
import type { HistoryLine, Step, Ticket } from '../tickets/queries';
import { CONFLICT_MESSAGE, STEP_CONFLICT_MESSAGE } from './messages';

const KEY = 'ARC-0001';
const BASE = `/api/v1/tickets/${KEY}`;

const STEPS: Step[] = [step(1, 'Write the queries', true), step(2, 'Write the page')];

const HISTORY: HistoryLine[] = [
  {
    at: Date.now(),
    actorId: USER_ID,
    actorName: 'Ben',
    field: 'status',
    from: null,
    to: 'backlog',
    note: 'created',
  },
  {
    at: Date.now(),
    actorId: USER_ID,
    actorName: 'Ben',
    field: 'blockedReason',
    from: null,
    to: 'Waiting for the API',
  },
];

function server() {
  return boardServer({
    entries: [
      entry(
        ticket({
          description: 'Columns and cards',
          labels: ['web'],
          stepsDone: 1,
          stepsTotal: 2,
          dependsOn: ['ARC-0002'],
          dependsOpen: ['ARC-0002'],
        }),
        STEPS,
        HISTORY,
      ),
      entry(ticket({ number: 2, title: 'Serve the API', dependents: [KEY] })),
    ],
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

// Another client changes the ticket and the change feed tells this one.
async function changeElsewhere(fake: ReturnType<typeof server>, change: Partial<Ticket>) {
  fake.bumpElsewhere(KEY, change);
  act(() => {
    FakeEventSource.latest().emit('change', { seq: 1, entity: 'ticket' });
  });
  await screen.findByText(/Version 2/);
}

function fieldConflict(label: string): string {
  return `${label} changed in the meantime. Your text is kept; save again to replace it.`;
}

describe('TicketPanel', () => {
  it('opens a ticket from its card with fields, tabs and history', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();

    expect(panel.getByRole('textbox', { name: 'Title' })).toHaveValue('Show the board');
    expect(panel.getByText(/Version 1/)).toBeInTheDocument();
    expect(panel.getByRole('combobox', { name: 'Status' })).toHaveTextContent('Backlog');
    expect(panel.getByRole('combobox', { name: 'Labels' })).toHaveValue('web');
    expect(panel.getByRole('tab', { name: 'Description' })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    expect(await panel.findByText('Columns and cards')).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'ARC-0002' })).toHaveClass('is-open');

    expect(panel.queryByRole('tab', { name: 'History' })).not.toBeInTheDocument();
    await userEvent.click(panel.getByRole('tab', { name: 'Activity' }));
    const activity = within(panel.getByRole('tablist', { name: 'Ticket activity' }));
    expect(activity.getByRole('tab', { name: 'Runs' })).toHaveAttribute('aria-selected', 'true');
    await userEvent.click(activity.getByRole('tab', { name: 'Merges' }));
    await userEvent.keyboard('{ArrowRight}');
    expect(activity.getByRole('tab', { name: 'History' })).toHaveFocus();
    await userEvent.keyboard('{Home}');
    expect(activity.getByRole('tab', { name: 'Runs' })).toHaveFocus();
    await userEvent.keyboard('{End}');
    expect(activity.getByRole('tab', { name: 'History' })).toHaveFocus();
    const history = panel.getByRole('tabpanel', { name: 'History' });
    expect(within(history).getByText('Created in Backlog')).toBeInTheDocument();
    expect(within(history).getByText('Waiting for the API')).toBeInTheDocument();

    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /ARC-0001/ })).toHaveFocus();
  });

  it('keeps unsaved text across Activity and reflects the actual save outcome', async () => {
    const fake = server();
    const { api } = fake;
    renderApp('/board');
    const panel = await openTicket();
    expect(panel.getByRole('status', { name: 'Ticket save state' })).toHaveTextContent('Saved');

    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    await userEvent.type(await panel.findByRole('textbox', { name: 'Description' }), ' updated');
    expect(panel.getByRole('status', { name: 'Ticket save state' })).toHaveTextContent(
      'Unsaved changes',
    );
    await userEvent.click(panel.getByRole('tab', { name: 'Activity' }));
    await userEvent.click(panel.getByRole('tab', { name: 'Description' }));
    expect(panel.getByRole('textbox', { name: 'Description' })).toHaveValue(
      'Columns and cards updated',
    );

    let release: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    api.set(`PATCH ${BASE}`, async () => {
      await held;
      return problem(500, 'save-failed', 'Ticket update failed');
    });
    await userEvent.click(panel.getByRole('button', { name: /Save/ }));
    expect(panel.getByRole('status', { name: 'Ticket save state' })).toHaveTextContent('Saving');
    release();
    await waitFor(() => {
      expect(panel.getByRole('status', { name: 'Ticket save state' })).toHaveTextContent(
        'Save failed',
      );
    });
    expect(panel.getByRole('textbox', { name: 'Description' })).toHaveValue(
      'Columns and cards updated',
    );
    api.set(`PATCH ${BASE}`, () => {
      fake.bumpElsewhere(KEY, { description: 'Columns and cards updated' });
      const item = fake.entries.get(KEY);
      return item ? json(200, item) : problem(404, 'ticket-not-found', KEY);
    });
    await userEvent.click(panel.getByRole('button', { name: /Save/ }));
    await waitFor(() => {
      expect(panel.getByRole('status', { name: 'Ticket save state' })).toHaveTextContent('Saved');
    });
  });

  it('saves an edited title with the version it read', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    const title = panel.getByRole('textbox', { name: 'Title' });
    await userEvent.clear(title);
    await userEvent.type(title, 'Show the whole board{Enter}');

    expect(await panel.findByText(/Version 2/)).toBeInTheDocument();
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      title: 'Show the whole board',
      version: 1,
    });
    const backlog = screen.getByRole('region', { name: 'Backlog' });
    expect(await within(backlog).findByText('Show the whole board')).toBeInTheDocument();
  });

  it('shows unsaved changes while the title differs from the saved one', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    const state = panel.getByRole('status', { name: 'Ticket save state' });
    expect(state).toHaveTextContent('Saved');
    await userEvent.type(panel.getByRole('textbox', { name: 'Title' }), ' more');
    expect(state).toHaveTextContent('Unsaved changes');
    expect(state).toHaveAttribute('data-state', 'dirty');
    await userEvent.keyboard('{Backspace>5/}');
    expect(state).toHaveTextContent('Saved');
  });

  it('shows unsaved changes while a property field differs from the saved one', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    const state = panel.getByRole('status', { name: 'Ticket save state' });
    const assignee = panel.getByRole('combobox', { name: 'Assignee' });
    await userEvent.type(assignee, 'ben');
    expect(state).toHaveTextContent('Unsaved changes');
    await userEvent.clear(assignee);
    expect(state).toHaveTextContent('Saved');
  });

  it('closes on an outside click and saves the title on blur', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    const title = panel.getByRole('textbox', { name: 'Title' });
    await userEvent.type(title, ' today');
    await userEvent.click(screen.getByRole('heading', { name: 'ARC board' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    });
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      title: 'Show the board today',
      version: 1,
    });
  });

  // Holds the title save until the test lets it through.
  function holdSaves(api: ReturnType<typeof server>['api']): () => void {
    const saveTitle = api.get(`PATCH ${BASE}`);
    let release: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    api.set(`PATCH ${BASE}`, async (request) => {
      await held;
      return saveTitle ? saveTitle(request) : problem(404, 'not-found', BASE);
    });
    return release;
  }

  it('closes after an outside click once a slow title save has landed', async () => {
    const { api } = server();
    const release = holdSaves(api);
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.type(panel.getByRole('textbox', { name: 'Title' }), ' today');
    await userEvent.click(screen.getByRole('heading', { name: 'ARC board' }));
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    release();

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    });
  });

  it('stays open when the person clicks back into the ticket while an outside click saves', async () => {
    const { api } = server();
    const release = holdSaves(api);
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.type(panel.getByRole('textbox', { name: 'Title' }), ' today');
    await userEvent.click(screen.getByRole('heading', { name: 'ARC board' }));
    await userEvent.click(panel.getByRole('tab', { name: 'Description' }));
    release();

    await waitFor(() => {
      expect(panel.getByRole('status', { name: 'Ticket save state' })).toHaveTextContent('Saved');
    });
    // the effects of the saved render decide whether the panel closes
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
  });

  it('keeps the title draft visible when an outside click cannot save it', async () => {
    const { api } = server();
    api.set(`PATCH ${BASE}`, () => problem(500, 'internal', 'write failed'));
    renderApp('/board');
    const panel = await openTicket();
    const title = panel.getByRole('textbox', { name: 'Title' });
    await userEvent.type(title, ' today');
    await userEvent.click(screen.getByRole('heading', { name: 'ARC board' }));

    expect(await panel.findByRole('alert')).toBeVisible();
    expect(title).toHaveValue('Show the board today');

    await userEvent.click(screen.getByRole('heading', { name: 'ARC board' }));
    await userEvent.click(screen.getByRole('button', { name: 'Leave' }));
    expect(title).not.toBeInTheDocument();
  });

  it('keeps an unsaved description until discarding it is confirmed', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const editor = await panel.findByRole('textbox', { name: 'Description' });
    await userEvent.type(editor, ' draft');
    await userEvent.click(screen.getByRole('heading', { name: 'ARC board' }));

    const confirmation = screen.getByRole('alertdialog', { name: 'Leave without saving?' });
    const backdrop = confirmation.parentElement;
    if (!backdrop) throw new Error('The confirmation has no backdrop.');
    await userEvent.click(backdrop);
    expect(editor).toHaveValue('Columns and cards draft');
    expect(editor).toHaveFocus();

    await userEvent.click(screen.getByRole('heading', { name: 'ARC board' }));
    await userEvent.click(screen.getByRole('button', { name: 'Leave' }));
    expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
  });

  it('dismisses only the modal over a ticket when clicking its backdrop', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Done');
    const acceptance = screen.getByRole('dialog', { name: /How can one tell/ });
    const backdrop = acceptance.parentElement;
    if (!backdrop) throw new Error('The acceptance dialog has no backdrop.');

    const field = within(acceptance).getByRole('textbox', { name: 'Acceptance' });
    await userEvent.type(field, 'It renders');
    await userEvent.click(backdrop);
    await userEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(field).toHaveValue('It renders');
    expect(field).toHaveFocus();
    await userEvent.click(backdrop);
    await userEvent.click(screen.getByRole('button', { name: 'Discard' }));

    expect(acceptance).not.toBeInTheDocument();
    expect(panel.getByRole('textbox', { name: 'Title' })).toBeVisible();
  });

  it('saves the labels when the field is left', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    const labels = panel.getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, ', ui ,');
    await userEvent.tab();

    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      labels: ['web', 'ui'],
      version: 1,
    });
    expect(labels).toHaveValue('web, ui');
  });

  it('offers the labels of the board and the dispatcher keywords, and saves the choice', async () => {
    const { api } = server();
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    renderApp('/board');
    const panel = await openTicket();
    const labels = panel.getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, ', ');
    const list = await panel.findByRole('listbox', { name: 'Labels' });
    await waitFor(() => {
      expect(optionNames(list)).toEqual([
        'api',
        'docs',
        'auto',
        'profile:large',
        'model:opus',
        'effort:high',
        'account:max',
      ]);
    });
    await userEvent.type(labels, 'opu');
    expect(optionNames(list)).toEqual(['model:opus']);
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(labels).toHaveValue('web, model:opus, ');
    await userEvent.keyboard('{Enter}');

    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      labels: ['web', 'model:opus'],
      version: 1,
    });
  });

  it('offers the assignees, and the target branches in use with those of the repository', async () => {
    const { api } = server();
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('combobox', { name: 'Assignee' }));
    const assignees = await panel.findByRole('listbox', { name: 'Assignee' });
    await waitFor(() => {
      expect(optionNames(assignees)).toEqual(['Ann', 'Ben']);
    });
    await userEvent.click(panel.getByRole('combobox', { name: 'Target branch' }));
    const branches = await panel.findByRole('listbox', { name: 'Target branch' });
    await waitFor(() => {
      expect(optionNames(branches)).toEqual(['main', 'release/2', 'develop']);
    });
    await userEvent.click(within(branches).getByRole('option', { name: 'release/2' }));
    await userEvent.tab();

    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      targetBranch: 'release/2',
      version: 1,
    });
  });

  it('keeps the branches in use when those of the repository cannot be read', async () => {
    const { api } = server();
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    api.set(`GET /api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/branches`, () =>
      problem(422, 'git-failed', 'git could not read the checkout'),
    );
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('combobox', { name: 'Target branch' }));
    const branches = await panel.findByRole('listbox', { name: 'Target branch' });
    await waitFor(() => {
      expect(optionNames(branches)).toEqual(['main', 'release/2']);
    });
    expect(
      within(panel.getByRole('region', { name: 'Properties' })).getByRole('status'),
    ).toHaveTextContent(KNOWN_VALUES_PROBLEM);
  });

  it('offers the specs the board already uses', async () => {
    const { api } = server();
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    renderApp('/board');
    const panel = await openTicket();
    const spec = panel.getByRole('combobox', { name: 'Spec' });
    await userEvent.type(spec, '00');
    const specs = await panel.findByRole('listbox', { name: 'Spec' });
    await waitFor(() => {
      expect(optionNames(specs)).toEqual(['001-login', '002-pay']);
    });
    await userEvent.keyboard('{ArrowDown}{Enter}{Enter}');

    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      spec: '001-login',
      version: 1,
    });
  });

  it('says so when the known values cannot be loaded and still takes typed text', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    const assignee = panel.getByRole('combobox', { name: 'Assignee' });
    await userEvent.type(assignee, 'Ann');
    expect(
      await within(panel.getByRole('region', { name: 'Properties' })).findByRole('status'),
    ).toHaveTextContent(KNOWN_VALUES_PROBLEM);
    await userEvent.tab();

    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      assignee: 'Ann',
      version: 1,
    });
  });

  it('saves a target branch and shows where the work happens', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    expect(panel.queryByRole('region', { name: 'Work' })).not.toBeInTheDocument();
    await userEvent.type(panel.getByRole('combobox', { name: 'Target branch' }), ' release/2 ');
    await userEvent.tab();

    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      targetBranch: 'release/2',
      version: 1,
    });
    const work = panel.getByRole('region', { name: 'Work' });
    expect(within(work).getByText('release/2')).toBeInTheDocument();
  });

  it('saves the spec and its task, and clears them with blank text', async () => {
    const { api } = boardServer({
      entries: [entry(ticket({ spec: '001-login', specTask: 'T012' }))],
    });
    renderApp('/board');
    const panel = await openTicket();
    const spec = panel.getByRole('combobox', { name: 'Spec' });
    expect(spec).toHaveValue('001-login');
    expect(panel.getByRole('textbox', { name: 'Spec task' })).toHaveValue('T012');
    await userEvent.clear(spec);
    await userEvent.type(spec, ' 002-board {Enter}');

    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      spec: '002-board',
      version: 1,
    });
    await userEvent.clear(panel.getByRole('textbox', { name: 'Spec task' }));
    await userEvent.tab();
    await panel.findByText(/Version 3/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({ specTask: null, version: 2 });
  });

  it('saves paths split by commas and interfaces split by semicolons', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    const touches = panel.getByRole('textbox', { name: 'Touches' });
    await userEvent.type(touches, 'src/login, ,docs ,');
    await userEvent.tab();
    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      touches: ['src/login', 'docs'],
      version: 1,
    });
    expect(touches).toHaveValue('src/login, docs');

    const produces = panel.getByRole('textbox', { name: 'Produces' });
    await userEvent.type(produces, 'POST /login, sets a cookie; GET /me{Enter}');
    await panel.findByText(/Version 3/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      produces: ['POST /login, sets a cookie', 'GET /me'],
      version: 2,
    });
    expect(produces).toHaveValue('POST /login, sets a cookie; GET /me');
    expect(panel.getByRole('textbox', { name: 'Consumes' })).toHaveValue('');
  });

  it('locks a list whose entry holds its separator', async () => {
    boardServer({
      entries: [
        entry(
          ticket({
            touches: ['docs/a,b.md'],
            consumes: ['GET /me; returns the user'],
            produces: ['POST /login, sets a cookie'],
          }),
        ),
      ],
    });
    renderApp('/board');
    const panel = await openTicket();
    expect(panel.getByRole('textbox', { name: 'Touches' })).toHaveAttribute('readonly');
    expect(panel.getByRole('textbox', { name: 'Consumes' })).toHaveAttribute('readonly');
    const produces = panel.getByRole('textbox', { name: 'Produces' });
    expect(produces).not.toHaveAttribute('readonly');
    expect(produces).toHaveValue('POST /login, sets a cookie');
  });

  it('shows why the daemon refused a spec', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    api.set(`PATCH ${BASE}`, () =>
      problem(422, 'value-too-long', 'the spec has more than 200 characters'),
    );
    await userEvent.type(panel.getByRole('combobox', { name: 'Spec' }), 'x{Enter}');

    expect(await panel.findByRole('alert')).toHaveTextContent(
      'the spec has more than 200 characters',
    );
  });

  it('has no blocked reason field on a ticket that is not blocked', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    expect(panel.queryByRole('textbox', { name: 'Blocked reason' })).not.toBeInTheDocument();
  });

  it('edits the blocked reason while blocked and drops the field when it moves on', async () => {
    const { api } = boardServer({
      entries: [
        entry(
          ticket({ status: 'blocked', column: 'blocked', blockedReason: 'Waiting for the API' }),
        ),
      ],
    });
    renderApp('/board');
    const blocked = await screen.findByRole('region', { name: 'Blocked' });
    await userEvent.click(await within(blocked).findByRole('button', { name: /ARC-0001/ }));
    const panel = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
    const reason = await panel.findByRole('textbox', { name: 'Blocked reason' });
    expect(reason).toHaveValue('Waiting for the API');
    await userEvent.clear(reason);
    await userEvent.type(reason, 'Waiting for a key{Enter}');
    await panel.findByText(/Version 2/);
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      blockedReason: 'Waiting for a key',
      version: 1,
    });

    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Planned');
    await waitFor(() => {
      expect(panel.queryByRole('textbox', { name: 'Blocked reason' })).not.toBeInTheDocument();
    });
  });

  it('lists the branch and worktree of a started ticket', async () => {
    boardServer({
      entries: [
        entry(
          ticket({
            status: 'in-progress',
            column: 'in-progress',
            branch: 'ticket/ARC-0001-show-the-board',
            worktree: 'C:/work/arches-worktrees/ARC-0001',
          }),
        ),
      ],
    });
    renderApp('/board');
    const column = await screen.findByRole('region', { name: 'In progress' });
    await userEvent.click(await within(column).findByRole('button', { name: /ARC-0001/ }));
    const panel = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
    const work = await panel.findByRole('region', { name: 'Work' });
    expect(within(work).getByText('ticket/ARC-0001-show-the-board')).toBeInTheDocument();
    expect(within(work).getByText('C:/work/arches-worktrees/ARC-0001')).toBeInTheDocument();
    const target = panel.getByRole('combobox', { name: 'Target branch' });
    expect(target).toHaveAttribute('readonly');
    expect(target).toHaveAttribute('title', 'Fixed once the ticket has started');
  });

  it('explains a target branch locked by a start elsewhere', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    api.set(`PATCH ${BASE}`, () => problem(422, 'target-branch-locked', 'locked'));
    await userEvent.type(panel.getByRole('combobox', { name: 'Target branch' }), 'main');
    await userEvent.tab();

    expect(await panel.findByRole('alert')).toHaveTextContent(
      'The target branch can only change before the ticket starts.',
    );
  });

  it('reports a version conflict, refetches and saves on retry', async () => {
    const fake = server();
    const { api } = fake;
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    const reads = () => api.requests(`GET ${BASE}`).length;
    const before = reads();

    const title = panel.getByRole('textbox', { name: 'Title' });
    await userEvent.clear(title);
    await userEvent.type(title, 'Mine{Enter}');

    expect(await panel.findByRole('alert')).toHaveTextContent(CONFLICT_MESSAGE);
    await waitFor(() => {
      expect(reads()).toBeGreaterThan(before);
    });
    expect(await panel.findByText('Changed elsewhere')).toBeInTheDocument();
    expect(title).toHaveValue('Mine');

    await userEvent.type(title, '{Enter}');
    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(panel.queryByRole('alert')).not.toBeInTheDocument();
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({ title: 'Mine', version: 2 });
  });

  it('edits the description in its tab', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const editor = await panel.findByRole('textbox', { name: 'Description' });
    await userEvent.clear(editor);
    await userEvent.type(editor, 'Eight columns');
    await userEvent.click(panel.getByRole('button', { name: /Save/ }));

    expect(await panel.findByText('Eight columns')).toBeInTheDocument();
    expect(panel.queryByRole('textbox', { name: 'Description' })).not.toBeInTheDocument();
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      description: 'Eight columns',
      version: 1,
    });
  });

  it('shows the problem when the daemon refuses a move', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: 'Acceptance' }));
    api.set(`POST ${BASE}/move`, () => problem(422, 'not-needed-human-only', 'people only'));
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Not needed');

    expect(await panel.findByRole('alert')).toHaveTextContent(
      'Only a person can mark a ticket as not needed.',
    );
    expect(panel.getByRole('combobox', { name: 'Status' })).toHaveTextContent('Backlog');
    expect(await lastBody(api.requests(`POST ${BASE}/move`))).toEqual({
      status: 'not-needed',
      version: 1,
    });
  });

  it('names the open dependency when a move to done is refused', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Done');

    const ask = within(await screen.findByRole('dialog', { name: /How can one tell/ }));
    await userEvent.type(ask.getByRole('textbox', { name: 'Acceptance' }), 'It renders');
    await userEvent.click(ask.getByRole('button', { name: 'Move to done' }));

    expect(await panel.findByRole('alert')).toHaveTextContent(
      'ARC-0001 waits on ARC-0002; finish those first.',
    );
    expect(await lastBody(api.requests(`POST ${BASE}/move`))).toEqual({
      status: 'done',
      version: 1,
      acceptance: 'It renders',
    });
  });

  it('moves the ticket to another column', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'In progress');

    const progress = screen.getByRole('region', { name: 'In progress' });
    expect(await within(progress).findByText('Show the board')).toBeInTheDocument();
    expect(panel.getByRole('combobox', { name: 'Status' })).toHaveTextContent('In progress');
  });

  it('stays open while an option is picked from a list that sits outside the panel', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('combobox', { name: 'Priority' }));
    await userEvent.click(await screen.findByRole('option', { name: 'Urgent' }));
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(panel.getByRole('combobox', { name: 'Priority' })).toHaveTextContent('Urgent');
  });

  it('moves the card on the answer to the move, before the cards come again', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    let release = (): void => undefined;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    let refetches = 0;
    api.set('GET /api/v1/cards', async () => {
      refetches += 1;
      await held;
      return json(200, { items: [] });
    });
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'In progress');

    const progress = screen.getByRole('region', { name: 'In progress' });
    expect(await within(progress).findByText('Show the board')).toBeInTheDocument();
    await waitFor(() => {
      expect(refetches).toBeGreaterThan(0);
    });
    release();
  });

  it('keeps a newer card when the answer to an earlier move comes late', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    let answer = (): void => undefined;
    const answered = new Promise<void>((resolve) => {
      answer = resolve;
    });
    const moved = ticket({ status: 'in-progress', column: 'in-progress', version: 2 });
    fake.api.set(`POST ${BASE}/move`, async () => {
      await answered;
      return json(200, moved);
    });
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'In progress');
    // meanwhile another client blocks the ticket twice over, and the board shows that
    fake.bumpElsewhere(KEY, { status: 'blocked', column: 'blocked' });
    fake.bumpElsewhere(KEY, {});
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 1, entity: 'ticket' });
    });
    const blocked = screen.getByRole('region', { name: 'Blocked' });
    expect(await within(blocked).findByText('Show the board')).toBeInTheDocument();

    // the refetch after the move stays out, so the board shows what the late answer did
    fake.api.set('GET /api/v1/cards', () => new Promise<Response>(() => undefined));
    const before = fake.api.requests('GET /api/v1/cards').length;
    answer();
    // the move asks for the cards again once its answer is in
    await waitFor(() => {
      expect(fake.api.requests('GET /api/v1/cards').length).toBeGreaterThan(before);
    });
    expect(within(blocked).getByText('Show the board')).toBeInTheDocument();
  });

  it('checks a step and adds one', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: 'Steps (1/2)' }));

    await userEvent.click(panel.getByRole('checkbox', { name: 'Step 2: Write the page' }));
    expect(await panel.findByRole('tab', { name: 'Steps (2/2)' })).toBeInTheDocument();
    expect(panel.getByRole('checkbox', { name: 'Step 2: Write the page' })).toBeChecked();
    expect(await lastBody(api.requests(`PATCH ${BASE}/steps/${stepId(2)}`))).toEqual({
      done: true,
      expectText: 'Write the page',
    });

    await userEvent.click(panel.getByRole('button', { name: 'Add step' }));
    const form = within(panel.getByRole('form', { name: 'New step' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Text' }), 'Write the tests{Enter}');

    expect(
      await panel.findByRole('checkbox', { name: 'Step 3: Write the tests' }),
    ).not.toBeChecked();
    expect(panel.queryByRole('form', { name: 'New step' })).not.toBeInTheDocument();
    expect(await lastBody(api.requests(`POST ${BASE}/steps`))).toEqual({ text: 'Write the tests' });
  });

  it('reports a step that changed in the meantime', async () => {
    const { entries } = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: 'Steps (1/2)' }));
    const item = entries.get(KEY);
    if (item) item.steps = [STEPS[0], step(2, 'Renamed')].flatMap((each) => (each ? [each] : []));

    await userEvent.click(panel.getByRole('checkbox', { name: 'Step 2: Write the page' }));
    expect(await panel.findByRole('alert')).toHaveTextContent(STEP_CONFLICT_MESSAGE);
    expect(await panel.findByRole('checkbox', { name: 'Step 2: Renamed' })).not.toBeChecked();
  });

  it('deletes the ticket after confirmation', async () => {
    const { api } = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Delete ticket' }));
    const confirm = within(panel.getByRole('alertdialog', { name: `Delete ${KEY}` }));
    expect(confirm.getByText(/cannot be undone/)).toBeInTheDocument();
    await userEvent.click(confirm.getByRole('button', { name: 'Delete for good' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    });
    const backlog = screen.getByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(within(backlog).queryByText('Show the board')).not.toBeInTheDocument();
    });
    const [request] = api.requests(`DELETE ${BASE}`);
    expect(new URL(request?.url ?? '').search).toBe('?version=1');
  });

  it('tells that the ticket is deleted in a toast without an undo', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Delete ticket' }));
    const confirm = within(panel.getByRole('alertdialog', { name: `Delete ${KEY}` }));
    await userEvent.click(confirm.getByRole('button', { name: 'Delete for good' }));

    expect(await screen.findByText(`${KEY} deleted`)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Undo' })).not.toBeInTheDocument();
  });

  it('shows a toast for a status change and puts the old status back on undo', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Planned');

    expect(await screen.findByText(`${KEY} moved to Planned`)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await waitFor(() => {
      expect(panel.getByRole('combobox', { name: 'Status' })).toHaveTextContent('Backlog');
    });
    expect(await screen.findByText(`${KEY} moved to Backlog`)).toBeInTheDocument();
  });

  it('says the run started when the status is set to a run column, and offers no Undo', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'In progress');

    expect(
      await screen.findByText(`${KEY} moved to In progress; the work run started`),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Undo' })).not.toBeInTheDocument();
  });

  it('says so in a toast when an undo meets a change made elsewhere', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await choose(panel.getByRole('combobox', { name: 'Status' }), 'Planned');
    expect(await screen.findByText(`${KEY} moved to Planned`)).toBeInTheDocument();

    fake.bumpElsewhere(KEY, { title: 'Theirs' });
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(await screen.findByText(`Could not undo the change of ${KEY}.`)).toBeInTheDocument();
  });

  it('shows a toast for a priority change and puts the old priority back on undo', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    const before = panel.getByRole('combobox', { name: 'Priority' }).textContent;
    await choose(panel.getByRole('combobox', { name: 'Priority' }), 'Urgent');

    expect(await screen.findByText(`${KEY} priority set to Urgent`)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await waitFor(() => {
      expect(panel.getByRole('combobox', { name: 'Priority' })).toHaveTextContent(before);
    });
  });

  it('keeps a title typed over a change elsewhere and replaces it on the second save', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    const title = panel.getByRole('textbox', { name: 'Title' });
    await userEvent.clear(title);
    await userEvent.type(title, 'Mine');
    await changeElsewhere(fake, { title: 'Theirs' });
    expect(title).toHaveValue('Mine');

    await userEvent.type(title, '{Enter}');
    expect(await panel.findByRole('alert')).toHaveTextContent(fieldConflict('Title'));
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
    expect(title).toHaveValue('Mine');

    await userEvent.type(title, '{Enter}');
    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(panel.queryByRole('alert')).not.toBeInTheDocument();
    expect(await lastBody(fake.api.requests(`PATCH ${BASE}`))).toEqual({
      title: 'Mine',
      version: 2,
    });
  });

  it('saves a field when only another field changed elsewhere', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.type(panel.getByRole('combobox', { name: 'Assignee' }), 'Ann');
    await changeElsewhere(fake, { labels: ['other'] });
    await userEvent.tab();

    expect(await panel.findByText(/Version 3/)).toBeInTheDocument();
    expect(await lastBody(fake.api.requests(`PATCH ${BASE}`))).toEqual({
      assignee: 'Ann',
      version: 2,
    });
  });

  it('keeps a description typed over a change elsewhere', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const editor = await panel.findByRole('textbox', { name: 'Description' });
    await userEvent.clear(editor);
    await userEvent.type(editor, 'Mine');
    await changeElsewhere(fake, { description: 'Theirs' });

    await userEvent.click(panel.getByRole('button', { name: /Save/ }));
    expect(await panel.findByRole('alert')).toHaveTextContent(fieldConflict('Description'));
    expect(fake.api.requests(`PATCH ${BASE}`)).toHaveLength(0);
    expect(editor).toHaveValue('Mine');

    await userEvent.click(panel.getByRole('button', { name: /Save/ }));
    expect(await panel.findByText('Mine')).toBeInTheDocument();
    expect(await lastBody(fake.api.requests(`PATCH ${BASE}`))).toEqual({
      description: 'Mine',
      version: 2,
    });
  });

  it('keeps the panel and a changed text open on Escape', async () => {
    server();
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    await userEvent.type(await panel.findByRole('textbox', { name: 'Description' }), ' more');
    await userEvent.keyboard('{Escape}');

    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(panel.getByRole('textbox', { name: 'Description' })).toHaveValue(
      'Columns and cards more',
    );

    await userEvent.click(panel.getByRole('button', { name: 'Cancel' }));
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    await userEvent.keyboard('{Escape}');
    expect(panel.queryByRole('textbox', { name: 'Description' })).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
  });

  it('keeps a busy control focusable and ignores it until the change is saved', async () => {
    const fake = server();
    const { api } = fake;
    renderApp('/board');
    const panel = await openTicket();
    let release: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    // the daemon answers only once the test releases it
    api.set(`PATCH ${BASE}`, async () => {
      await held;
      fake.bumpElsewhere(KEY, { needsPlanning: true });
      const item = fake.entries.get(KEY);
      return item ? json(200, item) : problem(404, 'ticket-not-found', KEY);
    });
    await userEvent.click(panel.getByRole('tab', { name: 'Steps (1/2)' }));
    const planning = panel.getByRole('checkbox', { name: 'Needs planning' });
    await userEvent.click(planning);

    await waitFor(() => {
      expect(planning).toHaveAttribute('aria-disabled', 'true');
    });
    expect(planning).not.toBeDisabled();
    expect(planning).toHaveFocus();
    const box = panel.getByRole('checkbox', { name: 'Step 2: Write the page' });
    expect(box).toHaveAttribute('aria-disabled', 'true');
    await userEvent.click(box);
    expect(api.requests(`PATCH ${BASE}/steps/${stepId(2)}`)).toHaveLength(0);
    expect(box).not.toBeChecked();
    expect(box).toHaveFocus();

    release();
    expect(await panel.findByText(/Version 2/)).toBeInTheDocument();
    expect(planning).toBeChecked();
    expect(planning).toHaveAttribute('aria-disabled', 'false');
  });

  it('retries a refused delete with the new version', async () => {
    const fake = server();
    renderApp('/board');
    const panel = await openTicket();
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await userEvent.click(panel.getByRole('button', { name: 'Delete ticket' }));
    const confirm = within(panel.getByRole('alertdialog', { name: `Delete ${KEY}` }));
    await userEvent.click(confirm.getByRole('button', { name: 'Delete for good' }));

    expect(await panel.findByRole('alert')).toHaveTextContent(CONFLICT_MESSAGE);
    expect(await panel.findByText(/Version 2/)).toBeInTheDocument();
    await userEvent.click(confirm.getByRole('button', { name: 'Delete for good' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    });
    const [, retry] = fake.api.requests(`DELETE ${BASE}`);
    expect(new URL(retry?.url ?? '').search).toBe('?version=2');
  });
});
