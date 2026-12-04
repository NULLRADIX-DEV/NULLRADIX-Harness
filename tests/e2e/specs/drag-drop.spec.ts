import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

function inColumn(page: Page, column: string, title: string) {
  return page
    .getByRole('region', { name: column })
    .getByRole('button', { name: new RegExp(title) });
}

test('a card moves by drag and by keyboard and stays after a reload', async ({ page, daemon }) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Drag me', needsPlanning: false });
  await page.goto('/board');
  await expect(inColumn(page, 'Backlog', 'Drag me')).toBeVisible();

  await inColumn(page, 'Backlog', 'Drag me').dragTo(page.getByRole('region', { name: 'Planned' }));
  await expect(inColumn(page, 'Planned', 'Drag me')).toBeVisible();
  await expect(page.getByText('ARC-0001 moved to Planned').first()).toBeVisible();

  await page.reload();
  await expect(inColumn(page, 'Planned', 'Drag me')).toBeVisible();
  await expect(inColumn(page, 'Backlog', 'Drag me')).toHaveCount(0);

  await inColumn(page, 'Planned', 'Drag me').focus();
  // a keyboard step passes the run columns, so it starts no run
  await page.keyboard.press('Shift+ArrowRight');
  await expect(inColumn(page, 'Blocked', 'Drag me')).toBeVisible();
  await expect(inColumn(page, 'Blocked', 'Drag me')).toBeFocused();
  await expect(inColumn(page, 'In progress', 'Drag me')).toHaveCount(0);
});
