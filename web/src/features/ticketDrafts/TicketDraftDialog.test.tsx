import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { gate } from '../../test/gate';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import {
  STORAGE_KEY,
  THREE,
  TITLE,
  detailOf,
  generate,
  openFromMenu,
  readyDraft,
  rowAt,
  rowsOf,
  runChanged,
  selectTile,
  setup,
  tileAt,
  titlesOf,
  type Scope,
} from '../../test/ticketDraftDialog';
import { DRAFT_RUN_ID, draftDto, draftItem, duplicate } from '../../test/ticketDraftServer';
import { TEXT_MAX } from './draftModel';
import { DRAFT_STORAGE_PREFIX } from './draftStore';
import { NO_ACCOUNT_MESSAGE, RUNNING_MESSAGE } from './messages';

// The invalid mark of every tile, in order.
function marks(dialog: Scope): (string | null)[] {
  return rowsOf(dialog).map((row) => within(row).getByRole('button').getAttribute('data-invalid'));
}

function titleField(dialog: Scope): HTMLElement {
  return detailOf(dialog).getByRole('textbox', { name: 'Title' });
}

describe('TicketDraftDialog', () => {
  it('writes the drafts, drops one with its dependencies and creates the rest', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    await generate(dialog);
    expect(await dialog.findByRole('heading', { name: 'Writing tickets...' })).toBeInTheDocument();
    expect(drafts.starts).toEqual(['Build a login']);
    expect(window.localStorage.getItem(STORAGE_KEY)).toBe(DRAFT_RUN_ID);

    drafts.draft = draftDto({
      state: 'ready',
      drafts: THREE,
      dropped: [{ index: 3, reason: 'the title is missing' }],
    });
    runChanged();
    expect(await dialog.findByRole('heading', { name: 'Review the tickets' })).toBeInTheDocument();
    expect(titlesOf(dialog)).toEqual([
      'Add the login form',
      'Check the password',
      'Lock the account',
    ]);
    expect(dialog.getByText('1 suggestion was left out')).toBeInTheDocument();
    expect(dialog.getByText('Suggestion 4: the title is missing')).toBeInTheDocument();
    const tiles = rowsOf(dialog);
    expect(within(rowAt(tiles, 2)).getByText('the sixth try is refused')).toBeInTheDocument();
    expect(within(rowAt(tiles, 2)).getByText('after #1, #2')).toBeInTheDocument();
    expect(within(rowAt(tiles, 0)).getByText('ui')).toBeInTheDocument();

    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    expect(titlesOf(dialog)).toEqual(['Check the password', 'Lock the account']);
    expect(within(rowAt(rowsOf(dialog), 1)).getByText('after #1')).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Create 2 tickets' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    });
    expect(drafts.accepts).toHaveLength(1);
    expect(drafts.accepts[0]?.map(({ title, dependsOn }) => ({ title, dependsOn }))).toEqual([
      { title: 'Check the password', dependsOn: [] },
      { title: 'Lock the account', dependsOn: [0] },
    ]);
    expect(await screen.findByText('Created 2 tickets: ARC-0001, ARC-0002')).toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('cancels while waiting and goes back to the text it kept', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    await generate(dialog);
    await userEvent.click(await dialog.findByRole('button', { name: 'Cancel' }));
    expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
    expect(drafts.cancels).toBe(1);
    expect(dialog.getByRole('textbox', { name: 'Description' })).toHaveValue('Build a login');
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('shows the result of a run that ended before it was cancelled', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    await generate(dialog);
    const cancel = await dialog.findByRole('button', { name: 'Cancel' });
    drafts.refusals.set('cancel', problem(409, 'run-finished', 'the run has ended'));
    drafts.draft = draftDto({ state: 'ready', drafts: THREE });
    await userEvent.click(cancel);
    expect(await dialog.findByRole('heading', { name: 'Review the tickets' })).toBeInTheDocument();
    expect(titlesOf(dialog)).toHaveLength(3);
    expect(window.localStorage.getItem(STORAGE_KEY)).toBe(DRAFT_RUN_ID);
  });

  it('discards while waiting: the run is cancelled, forgotten and the dialog closes', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    await generate(dialog);
    await userEvent.click(await dialog.findByRole('button', { name: 'Discard' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    });
    expect(drafts.cancels).toBe(1);
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('discards a review: forgotten, closed, nothing created', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(await dialog.findByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    expect(drafts.accepts).toEqual([]);
    expect(drafts.cancels).toBe(0);
  });

  it('shows why the run failed and tries again with the text', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    await generate(dialog);
    await dialog.findByRole('heading', { name: 'Writing tickets...' });
    drafts.draft = draftDto({
      state: 'failed',
      failure: { code: 'ticket-draft-run-failed', message: 'The run ended after 5 minutes.' },
    });
    runChanged();
    expect(await dialog.findByText('The run ended after 5 minutes.')).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Try again' }));
    expect(dialog.getByRole('textbox', { name: 'Description' })).toHaveValue('Build a login');
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('names a refused start: a draft is running, or no account is free', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    drafts.refusals.set('start', problem(409, 'ticket-draft-running', 'running'));
    await generate(dialog);
    expect(await dialog.findByText(RUNNING_MESSAGE)).toBeInTheDocument();
    drafts.refusals.set('start', problem(409, 'dispatch-no-account', 'none'));
    await userEvent.click(dialog.getByRole('button', { name: 'Generate tickets' }));
    expect(await dialog.findByText(NO_ACCOUNT_MESSAGE)).toBeInTheDocument();
    expect(dialog.queryByText(RUNNING_MESSAGE)).not.toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('shows the text refusal of the daemon under the field', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    drafts.refusals.set(
      'start',
      problem(422, 'ticket-draft-text-invalid', 'bad', [{ field: 'text', message: 'bad' }]),
    );
    await generate(dialog);
    expect(
      await dialog.findByText(/^The description has 1 to 32768 characters/),
    ).toBeInTheDocument();
  });

  it('marks the row of a duplicate title and keeps the drafts', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    drafts.refusals.set('accept', duplicate(1));
    renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(await dialog.findByRole('button', { name: 'Create 3 tickets' }));
    expect(
      await dialog.findByText('An open ticket already has the title of draft #2.'),
    ).toBeInTheDocument();
    expect(marks(dialog)).toEqual([null, 'true', null]);
    // the refused draft shows with its message at the title
    const title = detailOf(dialog).getByRole('textbox', { name: 'Title' });
    expect(title).toHaveValue('Check the password');
    expect(title).toHaveAccessibleDescription('draft 2 is taken');
    expect(detailOf(dialog).getByText('draft 2 is taken')).toBeInTheDocument();
    expect(titlesOf(dialog)).toHaveLength(3);
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
  });

  it('shows the daemon text for a title that another draft has', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    drafts.refusals.set('accept', duplicate(2, null));
    renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(await dialog.findByRole('button', { name: 'Create 3 tickets' }));
    expect(await dialog.findByText('taken')).toBeInTheDocument();
    expect(dialog.queryByText(/An open ticket already has/)).not.toBeInTheDocument();
    expect(marks(dialog)).toEqual([null, null, 'true']);
  });

  it('shows the field errors of a refused accept on their rows', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    drafts.refusals.set(
      'accept',
      problem(422, 'ticket-draft-invalid', 'draft 3: too long', [
        { field: 'drafts.2.acceptance', message: 'The acceptance is too long.' },
      ]),
    );
    renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(await dialog.findByRole('button', { name: 'Create 3 tickets' }));
    await dialog.findByText('Some drafts are not valid. The marked drafts say why.');
    expect(await detailOf(dialog).findByText('The acceptance is too long.')).toBeInTheDocument();
    expect(marks(dialog)).toEqual([null, null, 'true']);
  });

  it('keeps Create off once every draft is removed', async () => {
    const { drafts } = setup();
    readyDraft(drafts, [draftItem('Only one')]);
    renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(await dialog.findByRole('button', { name: 'Remove draft #1' }));
    expect(dialog.getByText('No tickets left')).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Create 0 tickets' })).toBeDisabled();
    expect(document.activeElement).toHaveTextContent('No tickets left');
  });

  it('moves the selection and the focus to the next draft after a removal', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    renderApp('/board');
    const dialog = await openFromMenu();
    await dialog.findByRole('heading', { name: 'Review the tickets' });
    await selectTile(dialog, 1);
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #2' }));
    expect(tileAt(dialog, 1)).toHaveFocus();
    expect(tileAt(dialog, 1)).toHaveAttribute('aria-current', 'true');
    expect(titleField(dialog)).toHaveValue('Lock the account');
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #2' }));
    expect(tileAt(dialog, 0)).toHaveFocus();
    expect(titleField(dialog)).toHaveValue('Add the login form');
  });

  it('keeps the selected draft selected when another one is removed', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    renderApp('/board');
    const dialog = await openFromMenu();
    await dialog.findByRole('heading', { name: 'Review the tickets' });
    await selectTile(dialog, 1);
    await selectTile(dialog, 0);
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    expect(titleField(dialog)).toHaveValue('Check the password');
    await selectTile(dialog, 1);
    expect(titleField(dialog)).toHaveValue('Lock the account');
  });

  async function refusedDuplicate() {
    const { drafts } = setup();
    readyDraft(drafts);
    drafts.refusals.set('accept', duplicate(1));
    renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(await dialog.findByRole('button', { name: 'Create 3 tickets' }));
    await dialog.findByText('An open ticket already has the title of draft #2.');
    return dialog;
  }

  it('marks the draft the daemon named by its place in the request, not by its first number', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    drafts.refusals.set('accept', duplicate(1));
    renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    await userEvent.click(await dialog.findByRole('button', { name: 'Create 2 tickets' }));
    await dialog.findByText('An open ticket already has the title of draft #2.');
    expect(marks(dialog)).toEqual([null, 'true']);
  });

  it('keeps the marks and messages of an accept when a ticket is added', async () => {
    const dialog = await refusedDuplicate();
    await userEvent.click(dialog.getByRole('button', { name: 'Add ticket' }));
    // no position moved, so the refusal still holds
    expect(marks(dialog).slice(0, 3)).toEqual([null, 'true', null]);
    expect(dialog.getByText('An open ticket already has the title of draft #2.')).toBeVisible();
    await selectTile(dialog, 1);
    expect(dialog.getByText('draft 2 is taken')).toBeInTheDocument();
  });

  it('keeps the marks of the drafts that stay when another is removed and renumbers the message', async () => {
    const dialog = await refusedDuplicate();
    await selectTile(dialog, 0);
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    // the mark follows the draft, not the place it had
    expect(marks(dialog)).toEqual(['true', null]);
    expect(dialog.getByText('An open ticket already has the title of draft #1.')).toBeVisible();
    expect(dialog.queryByText(/draft #2/)).not.toBeInTheDocument();
    expect(dialog.getByText('draft 2 is taken')).toBeInTheDocument();
  });

  it('drops the refusal once the refused draft is removed', async () => {
    const dialog = await refusedDuplicate();
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #2' }));
    expect(marks(dialog)).toEqual([null, null]);
    expect(dialog.queryByText(/An open ticket already has/)).not.toBeInTheDocument();
    await selectTile(dialog, 1);
    expect(dialog.queryByText('draft 2 is taken')).not.toBeInTheDocument();
  });

  it('keeps the run of a start that answers after the dialog is gone', async () => {
    const { drafts } = setup();
    const held = gate();
    drafts.holds.set('start', held.opened);
    const view = renderApp('/board');
    const dialog = await openFromMenu();
    await generate(dialog);
    await waitFor(() => {
      expect(drafts.starts).toHaveLength(1);
    });
    view.unmount();
    held.open();
    await waitFor(() => {
      expect(window.localStorage.getItem(STORAGE_KEY)).toBe(DRAFT_RUN_ID);
    });
  });

  it('forgets the run of an accept that answers after the dialog is gone', async () => {
    const { drafts } = setup();
    const held = gate();
    readyDraft(drafts);
    drafts.holds.set('accept', held.opened);
    const view = renderApp('/board');
    const dialog = await openFromMenu();
    await userEvent.click(await dialog.findByRole('button', { name: 'Create 3 tickets' }));
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    view.unmount();
    held.open();
    await waitFor(() => {
      expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    });
  });

  it('follows the draft another tab stored when a start finds one running', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    drafts.refusals.set('start', problem(409, 'ticket-draft-running', 'running'));
    drafts.draft = draftDto({ state: 'running' });
    window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
    await generate(dialog);
    expect(await dialog.findByRole('heading', { name: 'Writing tickets...' })).toBeInTheDocument();
  });

  it('forgets the refusal of a start once it follows the draft another tab stored', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    drafts.refusals.set('start', problem(409, 'ticket-draft-running', 'running'));
    drafts.draft = draftDto({ state: 'running' });
    window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
    await generate(dialog);
    await dialog.findByRole('heading', { name: 'Writing tickets...' });
    // that draft ends cancelled: the text comes back without the old refusal
    drafts.draft = draftDto({ state: 'cancelled' });
    runChanged();
    expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
    expect(dialog.queryByText(RUNNING_MESSAGE)).not.toBeInTheDocument();
  });

  it('discards while waiting even when the run is already gone', async () => {
    const { drafts } = setup();
    renderApp('/board');
    const dialog = await openFromMenu();
    await generate(dialog);
    const discard = await dialog.findByRole('button', { name: 'Discard' });
    drafts.refusals.set('cancel', problem(404, 'ticket-draft-not-found', 'no such draft'));
    await userEvent.click(discard);
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    });
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  describe('resume', () => {
    it('forgets a stored run that belongs to another board', async () => {
      const { drafts } = setup();
      window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
      drafts.draft = draftDto({ boardId: 'other-board', state: 'ready', drafts: THREE });
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
      await waitFor(() => {
        expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
      });
    });

    it('asks before a click outside discards text typed after a stale resume', async () => {
      setup();
      window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
      renderApp('/board');
      const dialog = await openFromMenu();
      await dialog.findByRole('heading', { name: 'Describe the work' });
      await userEvent.click(dialog.getByRole('textbox', { name: 'Description' }));
      await userEvent.paste('Half done');
      const backdrop = screen.getByRole('dialog', { name: TITLE }).parentElement;
      if (backdrop === null) throw new Error('the dialog has no backdrop');
      await userEvent.click(backdrop);
      expect(screen.getByRole('alertdialog', { name: 'Discard input?' })).toBeInTheDocument();
    });

    it('shows the review of a ready draft after a reload', async () => {
      const { drafts } = setup();
      readyDraft(drafts);
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(
        await dialog.findByRole('heading', { name: 'Review the tickets' }),
      ).toBeInTheDocument();
      expect(titlesOf(dialog)).toHaveLength(3);
      expect(drafts.starts).toEqual([]);
    });

    it('shows the wait of a running draft and then its review', async () => {
      const { drafts } = setup();
      window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
      drafts.draft = draftDto({ state: 'running' });
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(
        await dialog.findByRole('heading', { name: 'Writing tickets...' }),
      ).toBeInTheDocument();
      drafts.draft = draftDto({ state: 'ready', drafts: THREE });
      runChanged();
      expect(
        await dialog.findByRole('heading', { name: 'Review the tickets' }),
      ).toBeInTheDocument();
    });

    it('resumes after the dialog was closed and opened again', async () => {
      const { drafts } = setup();
      renderApp('/board');
      let dialog = await openFromMenu();
      await generate(dialog);
      await dialog.findByRole('heading', { name: 'Writing tickets...' });
      drafts.draft = draftDto({ state: 'ready', drafts: THREE });
      runChanged();
      await dialog.findByRole('heading', { name: 'Review the tickets' });
      await userEvent.keyboard('{Escape}');
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
      expect(window.localStorage.getItem(STORAGE_KEY)).toBe(DRAFT_RUN_ID);
      dialog = await openFromMenu();
      expect(
        await dialog.findByRole('heading', { name: 'Review the tickets' }),
      ).toBeInTheDocument();
      expect(titlesOf(dialog)).toHaveLength(3);
    });

    it('forgets a draft the daemon does not know', async () => {
      setup();
      window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
      await waitFor(() => {
        expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
      });
    });

    it('forgets a cancelled draft', async () => {
      const { drafts } = setup();
      window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
      drafts.draft = draftDto({ state: 'cancelled' });
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
      await waitFor(() => {
        expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
      });
    });

    it('offers a retry when the draft cannot be read', async () => {
      const { server, drafts } = setup();
      window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
      server.api.set(`GET /api/v1/ticket-drafts/${DRAFT_RUN_ID}`, () =>
        problem(503, 'runner-unreachable', 'down'),
      );
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(await dialog.findByText('Could not load the draft.')).toBeInTheDocument();
      server.api.set(`GET /api/v1/ticket-drafts/${DRAFT_RUN_ID}`, () =>
        json(200, draftDto({ state: 'ready', drafts: THREE })),
      );
      await userEvent.click(dialog.getByRole('button', { name: 'Try again' }));
      expect(
        await dialog.findByRole('heading', { name: 'Review the tickets' }),
      ).toBeInTheDocument();
      expect(drafts.starts).toEqual([]);
    });

    it('keeps the draft of one board away from another board', async () => {
      const { drafts } = setup();
      window.localStorage.setItem(`${DRAFT_STORAGE_PREFIX}other-board`, DRAFT_RUN_ID);
      drafts.draft = draftDto({ state: 'ready', drafts: THREE });
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
    });
  });

  describe('the text', () => {
    it('counts the characters and keeps Generate off while empty and above the limit', async () => {
      setup();
      renderApp('/board');
      const dialog = await openFromMenu();
      const generateButton = dialog.getByRole('button', { name: 'Generate tickets' });
      const field = dialog.getByRole('textbox', { name: 'Description' });
      expect(dialog.getByText('0 / 32768')).toBeInTheDocument();
      expect(generateButton).toBeDisabled();

      await userEvent.click(field);
      await userEvent.paste('   ');
      expect(dialog.getByText('0 / 32768')).toBeInTheDocument();
      expect(generateButton).toBeDisabled();

      fireEvent.change(field, { target: { value: 'a'.repeat(TEXT_MAX) } });
      expect(dialog.getByText('32768 / 32768')).toBeInTheDocument();
      expect(generateButton).toBeEnabled();

      fireEvent.change(field, { target: { value: 'a'.repeat(TEXT_MAX + 1) } });
      expect(dialog.getByText('32769 / 32768')).toBeInTheDocument();
      expect(generateButton).toBeDisabled();
      expect(field).toHaveAccessibleDescription('32769 / 32768');
    });

    it('counts UTF-16 units as the daemon does, so emoji weigh two', async () => {
      setup();
      renderApp('/board');
      const dialog = await openFromMenu();
      const field = dialog.getByRole('textbox', { name: 'Description' });
      fireEvent.change(field, { target: { value: '\u{1F600}'.repeat(20000) } });
      expect(dialog.getByText('40000 / 32768')).toBeInTheDocument();
      expect(dialog.getByRole('button', { name: 'Generate tickets' })).toBeDisabled();
    });

    it('trims as the daemon does: U+0085 is space, U+FEFF is not', async () => {
      setup();
      renderApp('/board');
      const dialog = await openFromMenu();
      const generateButton = dialog.getByRole('button', { name: 'Generate tickets' });
      const field = dialog.getByRole('textbox', { name: 'Description' });
      fireEvent.change(field, { target: { value: '\u0085 \u0085' } });
      expect(dialog.getByText('0 / 32768')).toBeInTheDocument();
      expect(generateButton).toBeDisabled();
      fireEvent.change(field, { target: { value: '\ufeff' } });
      expect(dialog.getByText('1 / 32768')).toBeInTheDocument();
      expect(generateButton).toBeEnabled();
    });

    it('does not start with the text above the limit when the form is submitted', async () => {
      const { drafts } = setup();
      renderApp('/board');
      const dialog = await openFromMenu();
      const field = dialog.getByRole('textbox', { name: 'Description' });
      fireEvent.change(field, { target: { value: 'a'.repeat(TEXT_MAX + 1) } });
      fireEvent.submit(screen.getByRole('dialog', { name: TITLE }));
      expect(drafts.starts).toEqual([]);
    });
  });

  describe('entry points', () => {
    it('opens from the board menu', async () => {
      setup();
      renderApp('/board');
      const dialog = await openFromMenu();
      expect(dialog.getByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
      expect(dialog.getByRole('textbox', { name: 'Description' })).toHaveFocus();
    });

    it('keeps the menu item off without a board', async () => {
      boardServer({ boards: [] });
      renderApp('/board');
      await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
      expect(screen.getByRole('menuitem', { name: TITLE })).toBeDisabled();
    });

    it('opens by the fromText link and drops it from the address', async () => {
      setup();
      renderApp('/board?fromText=1', { history: 'browser' });
      expect(await screen.findByRole('dialog', { name: TITLE })).toBeInTheDocument();
      await waitFor(() => {
        expect(window.location.search).toBe('');
      });
      expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
    });

    it('opens by the link on a page already open, and not again after it closes', async () => {
      setup();
      const { router } = renderApp('/board', { history: 'browser' });
      await screen.findByRole('button', { name: 'Boards' });
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      await act(() => router.navigate('/board?fromText=1'));
      const dialog = within(await screen.findByRole('dialog', { name: TITLE }));
      await waitFor(() => {
        expect(window.location.search).toBe('');
      });
      await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });

    it('only drops the link while there is no board', async () => {
      boardServer({ boards: [] });
      renderApp('/board?fromText=1', { history: 'browser' });
      expect(await screen.findByText('No board yet')).toBeInTheDocument();
      await waitFor(() => {
        expect(window.location.search).toBe('');
      });
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
  });

  it('leaves the drafts of the model as they are when the live stream repeats a change', async () => {
    const { drafts } = setup();
    readyDraft(drafts);
    renderApp('/board');
    const dialog = await openFromMenu();
    await dialog.findByRole('heading', { name: 'Review the tickets' });
    await selectTile(dialog, 2);
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #3' }));
    const before = drafts.reads;
    runChanged();
    await waitFor(() => {
      expect(drafts.reads).toBe(before + 1);
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(titlesOf(dialog)).toEqual(['Add the login form', 'Check the password']);
  });
});
