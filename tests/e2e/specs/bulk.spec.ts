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

test('Shift+ArrowRight moves the selection with the focused card and again to Blocked', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'First keys', needsPlanning: false });
  await daemon.api('POST', tickets, { title: 'Second keys', needsPlanning: false });
  await page.goto('/board');
  await expect(inColumn(page, 'Backlog', 'Second keys')).toBeVisible();

  await inColumn(page, 'Backlog', 'First keys').click({ modifiers: ['Control'] });
  await inColumn(page, 'Backlog', 'Second keys').click({ modifiers: ['Control'] });
  await inColumn(page, 'Backlog', 'First keys').focus();
  await page.keyboard.press('Shift+ArrowRight');
  await expect(inColumn(page, 'Planned', 'First keys')).toBeFocused();
  await expect(inColumn(page, 'Planned', 'Second keys')).toBeVisible();
  // The board shows the step before the daemon answers, and a press meanwhile is dropped.
  await expect(page.getByText('Moved 2 tickets to Planned').first()).toBeVisible();

  await page.keyboard.press('Shift+ArrowRight');
  await expect(inColumn(page, 'Blocked', 'First keys')).toBeFocused();
  await expect(inColumn(page, 'Blocked', 'Second keys')).toBeVisible();
  await expect(inColumn(page, 'In progress', 'First keys')).toHaveCount(0);
  await expect(inColumn(page, 'In progress', 'Second keys')).toHaveCount(0);
});
