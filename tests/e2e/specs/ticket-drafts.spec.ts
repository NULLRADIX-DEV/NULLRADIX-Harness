import type { Page } from '@playwright/test';
import type { Daemon } from '../support/daemon';
import { expect, test } from '../support/fixtures';
import { list, record, text } from '../support/json';
import { seedProject } from '../support/seed';

const REPLY = JSON.stringify([
  {
    title: 'Add the login form',
    description: 'People sign in with a mail and a password.',
    acceptance: '- the form shows both fields',
    labels: ['ui'],
  },
  { title: 'Check the password', description: 'Refuse a wrong password.', dependsOn: [0] },
  {
    title: 'Lock the account',
    description: 'Lock after five wrong tries.',
    acceptance: '- the sixth try is refused',
    dependsOn: [0, 1],
  },
]);

async function openDialog(page: Page) {
  await page.goto('/board');
  await page.getByRole('button', { name: 'Boards', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Tickets from text' }).click();
  return page.getByRole('dialog', { name: 'Tickets from text' });
}

async function cards(daemon: Daemon, boardId: string): Promise<Record<string, unknown>[]> {
  const found = list(await daemon.api('GET', `/api/v1/cards?boardId=${boardId}`), 'items');
  return found.map((card) => record(card, 'a card'));
}

test.describe('a reply of Claude', () => {
  test.use({ daemonEnv: { FAKE_CLAUDE_REPLY: REPLY } });

  test('turns a text into tickets with their dependencies', async ({ page, daemon }) => {
    const seed = await seedProject(daemon);
    const dialog = await openDialog(page);

    await dialog
      .getByRole('textbox', { name: 'Description' })
      .fill('Build a login with a lock after five tries. [fake-claude:reply]');
    await dialog.getByRole('button', { name: 'Generate tickets' }).click();

    await expect(dialog.getByRole('heading', { name: 'Review the tickets' })).toBeVisible();
    expect(await cards(daemon, seed.boardId)).toEqual([]);
    const rows = dialog.getByRole('list', { name: 'Tickets' }).getByRole('listitem');
    await expect(rows).toHaveCount(3);
    await expect(rows.nth(2)).toContainText('after #1, #2');

    // a reload resumes the review of the same run
    await page.reload();
    await page.getByRole('button', { name: 'Boards', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Tickets from text' }).click();
    await expect(dialog.getByRole('heading', { name: 'Review the tickets' })).toBeVisible();
    await expect(rows).toHaveCount(3);

    // the second tile is selected, then removed with the button of its detail
    await rows.nth(1).getByRole('button').click();
    await dialog.getByRole('button', { name: 'Remove draft #2' }).click();
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(1)).toContainText('after #1');

    // the draft that took its place is selected: its fields are edited before Create
    await dialog.getByRole('textbox', { name: 'Title' }).fill('Lock the account after five tries');
    await dialog.getByRole('button', { name: 'Add step' }).click();
    await page.keyboard.type('Count the wrong tries');
    const labels = dialog.getByRole('combobox', { name: 'Labels' });
    await labels.fill('security');
    await labels.press('Enter');
    await expect(dialog.getByRole('list', { name: 'Labels of this ticket' })).toContainText(
      'security',
    );
    await dialog.getByRole('button', { name: 'Create 2 tickets' }).click();

    await expect(page.getByText('Created 2 tickets: ARC-0001, ARC-0002')).toBeVisible();
    await expect(dialog).toBeHidden();
    const created = await cards(daemon, seed.boardId);
    expect(created.map((card) => card['title'])).toEqual(
      expect.arrayContaining(['Add the login form', 'Lock the account after five tries']),
    );
    const lock = record(await daemon.api('GET', '/api/v1/tickets/ARC-0002'), 'the ticket');
    const ticket = record(lock['ticket'], 'ticket');
    expect(ticket['dependsOn']).toEqual(['ARC-0001']);
    expect(ticket['labels']).toEqual(['security']);
    expect(list(lock, 'steps').map((step) => text(step, 'text'))).toEqual([
      'Count the wrong tries',
    ]);

    // Create forgot the run: the dialog starts at the text again
    const again = await openDialog(page);
    await expect(again.getByRole('heading', { name: 'Describe the work' })).toBeVisible();
  });
});

test('cancels a running draft and keeps the text', async ({ page, daemon }) => {
  await seedProject(daemon);
  const dialog = await openDialog(page);
  const field = dialog.getByRole('textbox', { name: 'Description' });
  await field.fill('Something slow. [fake-claude:sleep]');
  await dialog.getByRole('button', { name: 'Generate tickets' }).click();

  await expect(dialog.getByRole('heading', { name: 'Writing tickets...' })).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog.getByRole('heading', { name: 'Describe the work' })).toBeVisible();
  await expect(field).toHaveValue('Something slow. [fake-claude:sleep]');

  // the supervisor ends the process a moment after the cancel is accepted
  await expect
    .poll(async () => {
      const runs = list(await daemon.api('GET', '/api/v1/runs?limit=10'), 'items');
      return runs.map((run) => text(run, 'status'));
    })
    .toEqual(['cancelled']);
});

test('shows a failed run and tries again', async ({ page, daemon }) => {
  await seedProject(daemon);
  const dialog = await openDialog(page);
  const field = dialog.getByRole('textbox', { name: 'Description' });
  await field.fill('Broken. [fake-claude:fail]');
  await dialog.getByRole('button', { name: 'Generate tickets' }).click();

  await expect(dialog.getByText('No tickets were written.')).toBeVisible();
  await dialog.getByRole('button', { name: 'Try again' }).click();
  await expect(field).toHaveValue('Broken. [fake-claude:fail]');
});
