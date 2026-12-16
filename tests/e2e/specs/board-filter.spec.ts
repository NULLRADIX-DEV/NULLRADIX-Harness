import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

function card(page: Page, title: string) {
  return page
    .getByRole('region', { name: 'Backlog' })
    .getByRole('button', { name: new RegExp(title) });
}

test('a filter narrows the board, survives a reload and clears', async ({ page, daemon }) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  for (const [title, labels] of [
    ['Fix login', ['auth']],
    ['Write docs', ['docs']],
    ['Login page', ['ui']],
  ] as const) {
    await daemon.api('POST', tickets, { title, labels, needsPlanning: false });
  }
  await page.goto('/board');
  await expect(card(page, 'Write docs')).toBeVisible();

  await page.getByRole('searchbox', { name: 'Filter tickets' }).fill('login');
  await expect(card(page, 'Write docs')).toHaveCount(0);
  await expect(card(page, 'Fix login')).toBeVisible();
  await expect(card(page, 'Login page')).toBeVisible();
  await expect(page.getByRole('region', { name: 'Backlog' }).getByText('2 of 3')).toBeVisible();
  await expect(page).toHaveURL(/q=login/);

  await page.reload();
  await expect(page.getByRole('searchbox', { name: 'Filter tickets' })).toHaveValue('login');
  await expect(card(page, 'Fix login')).toBeVisible();
  await expect(card(page, 'Write docs')).toHaveCount(0);

  await page.getByRole('button', { name: 'Clear', exact: true }).click();
  await expect(card(page, 'Write docs')).toBeVisible();
  await expect(page).not.toHaveURL(/q=/);
});

test('the filter box and the density switch do not overlap on a narrow screen', async ({
  page,
  daemon,
}) => {
  await seedProject(daemon);
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto('/board');
  const box = await page.getByRole('searchbox', { name: 'Filter tickets' }).boundingBox();
  const density = await page.getByRole('radiogroup', { name: 'Card density' }).boundingBox();
  expect(box).not.toBeNull();
  expect(density).not.toBeNull();
  if (box === null || density === null) return;
  const separate =
    box.x + box.width <= density.x ||
    density.x + density.width <= box.x ||
    box.y + box.height <= density.y ||
    density.y + density.height <= box.y;
  expect(separate).toBe(true);
});
