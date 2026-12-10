import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import {
  STORAGE_KEY,
  THREE,
  TITLE,
  detailOf,
  expectNoCreateStarted,
  holdCreate,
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
import { DRAFT_RUN_ID, draftItem } from '../../test/ticketDraftServer';
import { DRAFTS_MAX, DRAFT_STEPS_MAX } from './draftModel';

async function review(items = THREE) {
  const { drafts } = setup();
  readyDraft(drafts, items);
  renderApp('/board');
  const dialog = await openFromMenu();
  await dialog.findByRole('heading', { name: 'Review the tickets' });
  return { drafts, dialog };
}

function field(dialog: Scope, name: string): HTMLElement {
  return detailOf(dialog).getByRole('textbox', { name });
}

// one input event per field instead of one per key; each key rerenders the whole review
async function replace(element: HTMLElement, text: string) {
  await userEvent.clear(element);
  if (text !== '') await userEvent.paste(text);
}

function marks(dialog: Scope): (string | null)[] {
  return rowsOf(dialog).map((row) => within(row).getByRole('button').getAttribute('data-invalid'));
}

function stepValues(dialog: Scope): string[] {
  const list = detailOf(dialog).getByRole('group', { name: /^Steps/ });
  return within(list)
    .queryAllByRole('textbox')
    .map((input) => (input as HTMLInputElement).value);
}

async function create(dialog: Scope, count: number) {
  await userEvent.click(
    dialog.getByRole('button', {
      name: `Create ${String(count)} ${count === 1 ? 'ticket' : 'tickets'}`,
    }),
  );
}

describe('editing the drafts', () => {
  it('sends every edited field of a draft', async () => {
    const { drafts, dialog } = await review([
      draftItem('Add the login form', { steps: ['first', 'second'], labels: ['ui'] }),
      draftItem('Check the password'),
    ]);
    await replace(field(dialog, 'Title'), 'Login form');
    await replace(field(dialog, 'Description'), 'Why it is needed');
    await replace(field(dialog, 'Acceptance'), '- it shows both fields');
    await replace(field(dialog, 'Step 1'), 'Sketch');
    await userEvent.click(detailOf(dialog).getByRole('button', { name: 'Move step 2 up' }));
    await userEvent.click(detailOf(dialog).getByRole('button', { name: 'Add step' }));
    await userEvent.keyboard('third');
    await userEvent.click(detailOf(dialog).getByRole('button', { name: 'Remove label ui' }));
    const labels = detailOf(dialog).getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, 'ap');
    await userEvent.click(await screen.findByRole('option', { name: 'api' }));
    await userEvent.type(labels, 'brand-new{Enter}');
    await create(dialog, 2);
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    expect(drafts.accepts[0]?.[0]).toEqual({
      title: 'Login form',
      description: 'Why it is needed',
      acceptance: '- it shows both fields',
      steps: ['second', 'Sketch', 'third'],
      labels: ['api', 'brand-new'],
      dependsOn: [],
    });
    expect(drafts.accepts[0]?.[1]?.title).toBe('Check the password');
  });

  it('shows what changed in the tile', async () => {
    const { dialog } = await review();
    await replace(field(dialog, 'Title'), 'Login screen');
    await replace(field(dialog, 'Acceptance'), '- it shows the logo');
    expect(titlesOf(dialog)[0]).toBe('Login screen');
    expect(within(rowAt(rowsOf(dialog), 0)).getByText('it shows the logo')).toBeInTheDocument();
  });

  it('keeps Create off for an empty title and marks the tile', async () => {
    const { drafts, dialog } = await review();
    await selectTile(dialog, 1);
    await replace(field(dialog, 'Title'), '');
    const button = dialog.getByRole('button', { name: 'Create 3 tickets' });
    expect(button).toBeDisabled();
    expect(marks(dialog)).toEqual([null, 'true', null]);
    expect(within(rowAt(rowsOf(dialog), 1)).getByText('Untitled')).toBeInTheDocument();
    expect(within(rowAt(rowsOf(dialog), 1)).getByText('Needs a title')).toBeInTheDocument();
    expect(field(dialog, 'Title')).toHaveAccessibleDescription('Give the ticket a title.');
    expect(button).toHaveAccessibleDescription('1 ticket needs a title.');
    // Enter in a field submits the form: the rule must hold there too
    holdCreate(drafts);
    fireEvent.submit(screen.getByRole('dialog', { name: TITLE }));
    await expectNoCreateStarted(dialog);
    expect(drafts.accepts).toEqual([]);

    await userEvent.type(field(dialog, 'Title'), '   ');
    expect(button).toBeDisabled();
    await userEvent.type(field(dialog, 'Title'), 'Check it');
    expect(button).toBeEnabled();
    expect(marks(dialog)).toEqual([null, null, null]);
  });

  it('adds an empty ticket, selects it and asks for its title', async () => {
    const { drafts, dialog } = await review();
    await userEvent.click(dialog.getByRole('button', { name: 'Add ticket' }));
    expect(rowsOf(dialog)).toHaveLength(4);
    expect(tileAt(dialog, 3)).toHaveAttribute('aria-current', 'true');
    expect(field(dialog, 'Title')).toHaveFocus();
    expect(field(dialog, 'Title')).toHaveValue('');
    expect(dialog.getByRole('button', { name: 'Create 4 tickets' })).toBeDisabled();
    await userEvent.keyboard('Reset the password');
    await create(dialog, 4);
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    expect(drafts.accepts[0]?.[3]).toEqual({
      title: 'Reset the password',
      description: '',
      acceptance: '',
      steps: [],
      labels: [],
      dependsOn: [],
    });
  });

  it('adds no ticket beyond the limit of the daemon', async () => {
    const items = Array.from({ length: DRAFTS_MAX - 1 }, (_, at) =>
      draftItem(`Ticket ${String(at)}`),
    );
    const { dialog } = await review(items);
    const add = dialog.getByRole('button', { name: 'Add ticket' });
    await userEvent.click(add);
    expect(rowsOf(dialog)).toHaveLength(DRAFTS_MAX);
    expect(add).toBeDisabled();
    expect(dialog.getByText(`At most ${String(DRAFTS_MAX)} tickets.`)).toBeInTheDocument();
  });

  it('adds a ticket after every draft was removed', async () => {
    const { dialog } = await review([draftItem('Only one')]);
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    expect(dialog.getByText('No tickets left')).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Add ticket' }));
    expect(field(dialog, 'Title')).toHaveFocus();
    expect(rowsOf(dialog)).toHaveLength(1);
  });
});

describe('the dependency checklist', () => {
  const FOUR = [...THREE, draftItem('Report the failures')];

  it('lists the other drafts by number and title and sends the boxes checked', async () => {
    const { drafts, dialog } = await review(FOUR);
    await selectTile(dialog, 3);
    const group = within(detailOf(dialog).getByRole('group', { name: 'Must be done after' }));
    expect(group.getAllByRole('checkbox').map((box) => box.closest('label')?.textContent)).toEqual([
      '#1 Add the login form',
      '#2 Check the password',
      '#3 Lock the account',
    ]);
    await userEvent.click(group.getByRole('checkbox', { name: '#3 Lock the account' }));
    expect(within(rowAt(rowsOf(dialog), 3)).getByText('after #3')).toBeInTheDocument();
    await userEvent.click(group.getByRole('checkbox', { name: '#1 Add the login form' }));
    await userEvent.click(group.getByRole('checkbox', { name: '#3 Lock the account' }));
    await create(dialog, 4);
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    expect(drafts.accepts[0]?.map((draft) => draft.dependsOn)).toEqual([[], [0], [0, 1], [0]]);
  });

  it('refuses a box that would make a cycle and says with which draft', async () => {
    const { drafts, dialog } = await review(FOUR);
    const group = () => within(detailOf(dialog).getByRole('group', { name: 'Must be done after' }));
    const direct = group().getByRole('checkbox', { name: '#2 Check the password' });
    const through = group().getByRole('checkbox', { name: '#3 Lock the account' });
    const free = group().getByRole('checkbox', { name: '#4 Report the failures' });
    expect(direct).toHaveAttribute('aria-disabled', 'true');
    expect(direct).toHaveAccessibleDescription('This would make a cycle with #2');
    expect(through).toHaveAccessibleDescription('This would make a cycle with #3');
    expect(free).not.toHaveAttribute('aria-disabled');

    await userEvent.click(direct);
    await userEvent.click(through);
    expect(direct).not.toBeChecked();
    expect(through).not.toBeChecked();
    expect(within(rowAt(rowsOf(dialog), 0)).queryByText(/^after/)).not.toBeInTheDocument();
    await create(dialog, 4);
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    expect(drafts.accepts[0]?.[0]?.dependsOn).toEqual([]);
  });

  it('frees a box once the dependency that made the cycle is unchecked', async () => {
    const { dialog } = await review(FOUR);
    await selectTile(dialog, 1);
    const group = () => within(detailOf(dialog).getByRole('group', { name: 'Must be done after' }));
    expect(group().getByRole('checkbox', { name: '#3 Lock the account' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    await userEvent.click(group().getByRole('checkbox', { name: '#1 Add the login form' }));
    await selectTile(dialog, 2);
    await userEvent.click(group().getByRole('checkbox', { name: '#2 Check the password' }));
    await selectTile(dialog, 1);
    expect(group().getByRole('checkbox', { name: '#3 Lock the account' })).not.toHaveAttribute(
      'aria-disabled',
    );
  });

  it('shifts the checked boxes when a draft is removed', async () => {
    const { drafts, dialog } = await review(FOUR);
    await selectTile(dialog, 3);
    await userEvent.click(
      within(detailOf(dialog).getByRole('group', { name: 'Must be done after' })).getByRole(
        'checkbox',
        { name: '#3 Lock the account' },
      ),
    );
    await selectTile(dialog, 0);
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    expect(within(rowAt(rowsOf(dialog), 2)).getByText('after #2')).toBeInTheDocument();
    await create(dialog, 3);
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    expect(drafts.accepts[0]?.map((draft) => draft.dependsOn)).toEqual([[], [0], [1]]);
  });

  it('says so when there is no other draft', async () => {
    const { dialog } = await review([draftItem('Alone')]);
    expect(detailOf(dialog).getByText('There are no other tickets.')).toBeInTheDocument();
  });
});

describe('the steps', () => {
  const STEPS = [draftItem('Build it', { steps: ['one', 'two', 'three'] })];

  it('moves a step and keeps the focus on its button', async () => {
    const { dialog } = await review(STEPS);
    const detail = detailOf(dialog);
    await userEvent.click(detail.getByRole('button', { name: 'Move step 3 up' }));
    expect(stepValues(dialog)).toEqual(['one', 'three', 'two']);
    expect(detail.getByRole('button', { name: 'Move step 2 up' })).toHaveFocus();
    await userEvent.click(detail.getByRole('button', { name: 'Move step 2 up' }));
    expect(stepValues(dialog)).toEqual(['three', 'one', 'two']);
    // the first step cannot go up: the focus goes to the button that still can
    expect(detail.getByRole('button', { name: 'Move step 1 up' })).toBeDisabled();
    expect(detail.getByRole('button', { name: 'Move step 1 down' })).toHaveFocus();
    await userEvent.click(detail.getByRole('button', { name: 'Move step 1 down' }));
    expect(stepValues(dialog)).toEqual(['one', 'three', 'two']);
    expect(detail.getByRole('button', { name: 'Move step 2 down' })).toHaveFocus();
  });

  it('removes a step, then the focus goes on to the next one and at last to Add step', async () => {
    const { dialog } = await review(STEPS);
    const detail = detailOf(dialog);
    await userEvent.click(detail.getByRole('button', { name: 'Remove step 2' }));
    expect(stepValues(dialog)).toEqual(['one', 'three']);
    expect(detail.getByRole('textbox', { name: 'Step 2' })).toHaveFocus();
    await userEvent.click(detail.getByRole('button', { name: 'Remove step 2' }));
    expect(detail.getByRole('textbox', { name: 'Step 1' })).toHaveFocus();
    await userEvent.click(detail.getByRole('button', { name: 'Remove step 1' }));
    expect(stepValues(dialog)).toEqual([]);
    expect(detail.getByRole('button', { name: 'Add step' })).toHaveFocus();
  });

  it('adds a step after Enter in a step and never creates the tickets by it', async () => {
    const { drafts, dialog } = await review(STEPS);
    holdCreate(drafts);
    await userEvent.click(field(dialog, 'Step 1'));
    await userEvent.keyboard('{Enter}');
    expect(stepValues(dialog)).toEqual(['one', '', 'two', 'three']);
    expect(field(dialog, 'Step 2')).toHaveFocus();
    // an empty step does not ask for another
    await userEvent.keyboard('{Enter}');
    expect(stepValues(dialog)).toEqual(['one', '', 'two', 'three']);
    await expectNoCreateStarted(dialog);
    expect(drafts.accepts).toEqual([]);
  });

  it('leaves a blank step out of what is sent', async () => {
    const { drafts, dialog } = await review(STEPS);
    await userEvent.click(detailOf(dialog).getByRole('button', { name: 'Add step' }));
    await userEvent.type(field(dialog, 'Step 4'), '  last ');
    await userEvent.click(detailOf(dialog).getByRole('button', { name: 'Add step' }));
    await create(dialog, 1);
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    expect(drafts.accepts[0]?.[0]?.steps).toEqual(['one', 'two', 'three', 'last']);
  });

  it('counts the steps and stops adding at the limit of the daemon', async () => {
    const many = Array.from({ length: DRAFT_STEPS_MAX }, (_, at) => `Step text ${String(at)}`);
    const { dialog } = await review([draftItem('Big', { steps: many })]);
    const detail = detailOf(dialog);
    expect(detail.getByText('30 / 30')).toBeInTheDocument();
    expect(detail.getByRole('button', { name: 'Add step' })).toBeDisabled();
    expect(detail.getByText('At most 30 steps.')).toBeInTheDocument();
    await userEvent.click(detail.getByRole('button', { name: 'Remove step 30' }));
    expect(detail.getByText('29 / 30')).toBeInTheDocument();
    await userEvent.click(detail.getByRole('button', { name: 'Add step' }));
    expect(detail.getByText('30 / 30')).toBeInTheDocument();
    expect(detail.getByRole('button', { name: 'Add step' })).toBeDisabled();
  });
});

describe('the labels', () => {
  it('suggests the known labels of the board without the ones the draft has', async () => {
    const { dialog } = await review([draftItem('Build it', { labels: ['api'] })]);
    const labels = detailOf(dialog).getByRole('combobox', { name: 'Labels' });
    await userEvent.click(labels);
    const names = (await screen.findAllByRole('option')).map((option) => option.textContent);
    expect(names).toContain('docs');
    expect(names).toContain('web');
    expect(names).not.toContain('api');
  });

  it('marks a label that is new, in the chip and while typing', async () => {
    const { dialog } = await review([draftItem('Build it', { labels: ['web', 'ui'] })]);
    const chips = detailOf(dialog).getByRole('list', { name: 'Labels of this ticket' });
    const chip = (name: string) => within(chips).getByText(name).closest('li');
    await waitFor(() => {
      expect(chip('ui')).toHaveTextContent('new');
    });
    expect(chip('web')).not.toHaveTextContent('new');
    await userEvent.type(detailOf(dialog).getByRole('combobox', { name: 'Labels' }), 'fresh');
    expect(detailOf(dialog).getByText('New: fresh')).toBeInTheDocument();
  });

  it('adds a typed label with Enter once, whatever its case, and never creates the tickets', async () => {
    const { drafts, dialog } = await review([draftItem('Build it', { labels: ['Web'] })]);
    holdCreate(drafts);
    const labels = detailOf(dialog).getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, 'wEb{Enter}');
    await userEvent.type(labels, 'docs, ux{Enter}');
    const chips = detailOf(dialog).getByRole('list', { name: 'Labels of this ticket' });
    expect(
      within(chips)
        .getAllByRole('listitem')
        .map((chip) => chip.textContent),
    ).toEqual([
      expect.stringMatching(/^Web/),
      expect.stringMatching(/^docs/),
      expect.stringMatching(/^ux/),
    ]);
    expect(labels).toHaveValue('');
    await expectNoCreateStarted(dialog);
    expect(drafts.accepts).toEqual([]);
    expect(within(rowAt(rowsOf(dialog), 0)).getByText('ux')).toBeInTheDocument();
  });

  it('removes a label by its chip', async () => {
    const { drafts, dialog } = await review([draftItem('Build it', { labels: ['web', 'docs'] })]);
    await userEvent.click(detailOf(dialog).getByRole('button', { name: 'Remove label web' }));
    await create(dialog, 1);
    await waitFor(() => {
      expect(drafts.accepts).toHaveLength(1);
    });
    expect(drafts.accepts[0]?.[0]?.labels).toEqual(['docs']);
  });
});

describe('the selection', () => {
  it('moves with the arrow keys, Home and End, and the focus goes with it', async () => {
    const { dialog } = await review();
    expect(tileAt(dialog, 0)).toHaveAttribute('aria-current', 'true');
    expect(rowsOf(dialog).map((row) => within(row).getByRole('button').tabIndex)).toEqual([
      0, -1, -1,
    ]);
    act(() => {
      tileAt(dialog, 0).focus();
    });
    await userEvent.keyboard('{ArrowDown}');
    expect(tileAt(dialog, 1)).toHaveFocus();
    expect(tileAt(dialog, 1)).toHaveAttribute('aria-current', 'true');
    expect(field(dialog, 'Title')).toHaveValue('Check the password');
    expect(rowsOf(dialog).map((row) => within(row).getByRole('button').tabIndex)).toEqual([
      -1, 0, -1,
    ]);
    await userEvent.keyboard('{End}');
    expect(tileAt(dialog, 2)).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(tileAt(dialog, 2)).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(tileAt(dialog, 1)).toHaveFocus();
    await userEvent.keyboard('{Home}');
    expect(tileAt(dialog, 0)).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(tileAt(dialog, 0)).toHaveFocus();
    expect(field(dialog, 'Title')).toHaveValue('Add the login form');
  });

  it('keeps what was typed in a draft while another one is looked at', async () => {
    const { dialog } = await review();
    await replace(field(dialog, 'Title'), 'Login screen');
    await selectTile(dialog, 2);
    await selectTile(dialog, 0);
    expect(field(dialog, 'Title')).toHaveValue('Login screen');
  });
});

describe('what the daemon refused', () => {
  const WITH_STEPS = [
    THREE[0] ?? draftItem('x'),
    draftItem('Check the password', { labels: ['ui'] }),
    draftItem('Lock the account', { steps: ['one', 'two'] }),
  ];

  it('selects the first refused draft and shows each message at its field', async () => {
    const { drafts, dialog } = await review(WITH_STEPS);
    drafts.refusals.set(
      'accept',
      problem(422, 'ticket-draft-invalid', 'draft 2: bad label', [
        { field: 'drafts.2.steps', message: 'step 1 is too long' },
        { field: 'drafts.1.labels', message: 'the label is too long' },
      ]),
    );
    await create(dialog, 3);
    expect(
      await dialog.findByText('Some drafts are not valid. The marked drafts say why.'),
    ).toBeInTheDocument();
    expect(tileAt(dialog, 2)).toHaveAttribute('aria-current', 'true');
    expect(marks(dialog)).toEqual([null, 'true', 'true']);
    const steps = detailOf(dialog).getByRole('group', { name: /^Steps/ });
    expect(within(steps).getByText('step 1 is too long')).toBeInTheDocument();
    // the focus lands on the first field to fix
    expect(field(dialog, 'Step 1')).toHaveFocus();
    expect(field(dialog, 'Step 1')).toHaveAccessibleDescription('step 1 is too long');

    await selectTile(dialog, 1);
    expect(detailOf(dialog).getByText('the label is too long')).toBeInTheDocument();
    expect(detailOf(dialog).getByRole('combobox', { name: 'Labels' })).toHaveAccessibleDescription(
      'the label is too long',
    );
  });

  it('drops the message of a field once it is edited and keeps the others', async () => {
    const { drafts, dialog } = await review(WITH_STEPS);
    drafts.refusals.set(
      'accept',
      problem(422, 'ticket-draft-invalid', 'bad', [
        { field: 'drafts.2.steps', message: 'step 1 is too long' },
        { field: 'drafts.2.acceptance', message: 'the acceptance is too long' },
      ]),
    );
    await create(dialog, 3);
    await dialog.findByText('step 1 is too long');
    await userEvent.type(field(dialog, 'Step 1'), '!');
    expect(dialog.queryByText('step 1 is too long')).not.toBeInTheDocument();
    expect(dialog.getByText('the acceptance is too long')).toBeInTheDocument();
    expect(marks(dialog)).toEqual([null, null, 'true']);
    await userEvent.type(field(dialog, 'Acceptance'), '!');
    expect(marks(dialog)).toEqual([null, null, null]);
  });

  it('shows a problem with a field it has no place for', async () => {
    const { drafts, dialog } = await review();
    drafts.refusals.set(
      'accept',
      problem(422, 'ticket-draft-invalid', 'bad', [
        { field: 'drafts.0.description', message: 'the description is too long' },
        { field: 'drafts.0.plan', message: 'a field nobody knows' },
      ]),
    );
    await create(dialog, 3);
    expect(await detailOf(dialog).findByText('the description is too long')).toBeInTheDocument();
    expect(detailOf(dialog).getByText('a field nobody knows')).toBeInTheDocument();
  });
});

describe('leaving with edits', () => {
  async function edited() {
    const view = await review();
    await replace(field(view.dialog, 'Title'), 'Login screen');
    return view;
  }

  const PROMPT = 'Discard edited drafts';

  it('asks on Escape, keeps the drafts on Keep editing and puts the focus back on the tile', async () => {
    const { dialog } = await edited();
    await userEvent.keyboard('{Escape}');
    const prompt = await screen.findByRole('alertdialog', { name: PROMPT });
    expect(within(prompt).getByText('Discard the edited drafts?')).toBeInTheDocument();
    expect(within(prompt).getByRole('button', { name: 'Keep editing' })).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(tileAt(dialog, 0)).toHaveFocus();
    expect(field(dialog, 'Title')).toHaveValue('Login screen');
    await userEvent.keyboard('{Escape}');
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Keep editing' }),
    );
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
    expect(tileAt(dialog, 0)).toHaveFocus();
  });

  it('closes on Discard, keeps the run and shows the drafts of the model when it opens again', async () => {
    await edited();
    await userEvent.keyboard('{Escape}');
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Discard' }),
    );
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toBe(DRAFT_RUN_ID);
    const again = await openFromMenu();
    await again.findByRole('heading', { name: 'Review the tickets' });
    expect(titlesOf(again)[0]).toBe('Add the login form');
  });

  it('closes at once when nothing was edited, or only blanks', async () => {
    const { dialog } = await review();
    await userEvent.click(field(dialog, 'Title'));
    await userEvent.type(field(dialog, 'Title'), '  ');
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('asks for a removed draft', async () => {
    const { dialog } = await review();
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    await userEvent.keyboard('{Escape}');
    expect(await screen.findByRole('alertdialog', { name: PROMPT })).toBeInTheDocument();
  });

  it('asks for an added draft', async () => {
    const { dialog } = await review();
    await userEvent.click(dialog.getByRole('button', { name: 'Add ticket' }));
    await userEvent.keyboard('{Escape}');
    expect(await screen.findByRole('alertdialog', { name: PROMPT })).toBeInTheDocument();
  });

  it('asks before the Discard button forgets edited drafts', async () => {
    const { drafts } = await edited();
    await userEvent.click(screen.getByRole('button', { name: 'Discard' }));
    const prompt = await screen.findByRole('alertdialog', { name: PROMPT });
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toBe(DRAFT_RUN_ID);
    await userEvent.click(within(prompt).getByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    expect(drafts.accepts).toEqual([]);
  });

  it('asks before Try again throws edited drafts away', async () => {
    const { dialog } = await edited();
    await userEvent.click(dialog.getByRole('button', { name: 'Try again' }));
    const prompt = await screen.findByRole('alertdialog', { name: PROMPT });
    expect(dialog.queryByRole('heading', { name: 'Describe the work' })).not.toBeInTheDocument();
    await userEvent.click(within(prompt).getByRole('button', { name: 'Discard' }));
    expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('does not ask when Try again or Discard find the drafts as written', async () => {
    const { dialog } = await review();
    await userEvent.click(dialog.getByRole('button', { name: 'Try again' }));
    expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('asks once for a click outside, not again after it is confirmed', async () => {
    await edited();
    const backdrop = screen.getByRole('dialog', { name: TITLE }).parentElement;
    if (backdrop === null) throw new Error('the dialog has no backdrop');
    await userEvent.click(backdrop);
    const ask = await screen.findByRole('alertdialog', { name: 'Discard input?' });
    await userEvent.click(within(ask).getByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('does not create the tickets while the question is open', async () => {
    const { drafts, dialog } = await edited();
    holdCreate(drafts);
    await userEvent.keyboard('{Escape}');
    await screen.findByRole('alertdialog', { name: PROMPT });
    fireEvent.submit(screen.getByRole('dialog', { name: TITLE }));
    await expectNoCreateStarted(dialog);
    expect(drafts.accepts).toEqual([]);
  });
});

describe('Enter in the fields of a draft', () => {
  it('does nothing in an empty or blank label field and never creates the tickets', async () => {
    const { drafts, dialog } = await review();
    holdCreate(drafts);
    const labels = detailOf(dialog).getByRole('combobox', { name: 'Labels' });
    await userEvent.click(labels);
    await userEvent.keyboard('{Enter}');
    await userEvent.type(labels, '   {Enter}');
    await expectNoCreateStarted(dialog);
    expect(drafts.accepts).toEqual([]);
  });

  it('adds no step after Enter in a step the daemon would trim away', async () => {
    const { dialog } = await review([draftItem('Build it', { steps: ['one'] })]);
    // U+0085 is white space for the daemon, though a JavaScript trim keeps it
    fireEvent.change(field(dialog, 'Step 1'), { target: { value: String.fromCharCode(0x85) } });
    await userEvent.click(field(dialog, 'Step 1'));
    await userEvent.keyboard('{Enter}');
    expect(stepValues(dialog)).toHaveLength(1);
  });
});

describe('the title of a draft', () => {
  it('is announced as required', async () => {
    const { dialog } = await review();
    expect(field(dialog, 'Title')).toHaveAttribute('aria-required', 'true');
  });
});

describe('while the tickets are being created', () => {
  it('locks every field of the draft and the Add and Remove buttons', async () => {
    const { drafts, dialog } = await review([
      draftItem('Build it', { steps: ['one'], labels: ['ui'] }),
      draftItem('Test it'),
    ]);
    const held = holdCreate(drafts);
    await create(dialog, 2);
    await waitFor(() => {
      expect(field(dialog, 'Title')).toBeDisabled();
    });
    const detail = detailOf(dialog);
    expect(field(dialog, 'Description')).toBeDisabled();
    expect(field(dialog, 'Acceptance')).toBeDisabled();
    expect(field(dialog, 'Step 1')).toBeDisabled();
    expect(detail.getByRole('button', { name: 'Add step' })).toBeDisabled();
    expect(detail.getByRole('button', { name: 'Remove label ui' })).toBeDisabled();
    expect(detail.getByRole('combobox', { name: 'Labels' })).toBeDisabled();
    expect(detail.getByRole('checkbox', { name: /Test it/ })).toBeDisabled();
    expect(detail.getByRole('button', { name: 'Remove draft #1' })).toBeDisabled();
    expect(dialog.getByRole('button', { name: 'Add ticket' })).toBeDisabled();
    held.open();
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    });
  });
});

describe('where the focus goes', () => {
  it('lands on the empty list when Keep editing finds no draft left', async () => {
    const { dialog } = await review([draftItem('Only one')]);
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #1' }));
    await userEvent.keyboard('{Escape}');
    await screen.findByRole('alertdialog', { name: 'Discard edited drafts' });
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(dialog.getByText('No tickets left').closest('[tabindex="-1"]')).toHaveFocus();
  });

  it('lands on the heading of the draft when a refusal names no field it shows', async () => {
    const { drafts, dialog } = await review();
    drafts.refusals.set(
      'accept',
      problem(422, 'ticket-draft-invalid', 'bad', [
        { field: 'drafts.0.plan', message: 'a field nobody knows' },
      ]),
    );
    await create(dialog, 3);
    expect(await detailOf(dialog).findByText('a field nobody knows')).toBeInTheDocument();
    expect(detailOf(dialog).getByRole('heading', { name: 'Ticket #1' })).toHaveFocus();
  });

  it('lands on the message when a refusal names no draft at all', async () => {
    const { drafts, dialog } = await review();
    drafts.refusals.set('accept', problem(409, 'ticket-draft-cycle', 'the drafts wait in a ring'));
    await create(dialog, 3);
    const message = await dialog.findByText('the drafts wait in a ring');
    expect(message.closest('[tabindex="-1"]')).toHaveFocus();
  });

  it('does not take the focus from a draft that is only missing its title', async () => {
    const { dialog } = await review([draftItem('Build it'), draftItem('')]);
    await userEvent.click(dialog.getByRole('button', { name: 'Add ticket' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Remove draft #3' }));
    expect(tileAt(dialog, 1)).toHaveFocus();
  });
});

describe('a run that goes away under an open question', () => {
  it('drops the question, so Escape and Create work in the text step again', async () => {
    const { drafts, dialog } = await review();
    await replace(field(dialog, 'Title'), 'Login screen');
    await userEvent.keyboard('{Escape}');
    await screen.findByRole('alertdialog', { name: 'Discard edited drafts' });
    drafts.draft = undefined;
    runChanged();
    expect(await dialog.findByRole('heading', { name: 'Describe the work' })).toBeInTheDocument();
    // one Escape closes: nothing is left to ask
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
  });
});
