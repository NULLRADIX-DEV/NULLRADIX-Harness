import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('leaving a ticket with an unsaved description asks first', async ({ page, daemon }) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Guarded ticket', needsPlanning: false });
  await page.goto('/board');
  await page
    .getByRole('region', { name: 'Backlog' })
    .getByRole('button', { name: /Guarded ticket/ })
    .click();
  const panel = page.getByRole('dialog', { name: 'Ticket ARC-0001' });
  await panel.getByRole('button', { name: 'Edit' }).click();
  const editor = panel.getByRole('textbox', { name: 'Description' });
  await editor.fill('Unsaved words');

  await page.getByRole('link', { name: 'Inbox' }).click();
  const ask = page.getByRole('alertdialog', { name: 'Leave without saving?' });
  await expect(ask).toBeVisible();
  await ask.getByRole('button', { name: 'Stay' }).click();
  await expect(editor).toHaveValue('Unsaved words');
  await expect(page).toHaveURL(/\/board/);

  await page.getByRole('link', { name: 'Inbox' }).click();
  await ask.getByRole('button', { name: 'Leave' }).click();
  await expect(page).toHaveURL(/\/inbox/);
});
