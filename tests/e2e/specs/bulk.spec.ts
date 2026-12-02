import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

function inColumn(page: Page, column: string, title: string) {
  return page
    .getByRole('region', { name: column })
    .getByRole('button', { name: new RegExp(title) });
}

test('two cards selected with Ctrl+click move to Planned from the bar', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'First bulk', needsPlanning: false });
  await daemon.api('POST', tickets, { title: 'Second bulk', needsPlanning: false });
  await daemon.api('POST', tickets, { title: 'Left alone', needsPlanning: false });
  await page.goto('/board');
  await expect(inColumn(page, 'Backlog', 'Left alone')).toBeVisible();

  await inColumn(page, 'Backlog', 'First bulk').click({ modifiers: ['Control'] });
  await inColumn(page, 'Backlog', 'Second bulk').click({ modifiers: ['Control'] });
  const bar = page.getByRole('toolbar', { name: 'Bulk actions' });
  await expect(bar).toContainText('2 selected');

  await bar.getByRole('button', { name: 'Move to' }).click();
  await page.getByRole('menuitem', { name: 'Planned' }).click();
  await expect(page.getByText('Moved 2 tickets to Planned').first()).toBeVisible();
  await expect(inColumn(page, 'Planned', 'First bulk')).toBeVisible();
  await expect(inColumn(page, 'Planned', 'Second bulk')).toBeVisible();
  await expect(inColumn(page, 'Backlog', 'Left alone')).toBeVisible();
  await expect(bar).toHaveCount(0);
});
