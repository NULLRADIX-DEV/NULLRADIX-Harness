import type { Locator, Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

async function width(node: Locator): Promise<number> {
  const box = await node.boundingBox();
  if (!box) throw new Error('the node has no box');
  return box.width;
}

async function openTicket(page: Page): Promise<Locator> {
  await page
    .getByRole('region', { name: 'Backlog' })
    .getByRole('button', { name: /Wide ticket/ })
    .click();
  return page.getByRole('dialog', { name: 'Ticket ARC-0001' });
}

test('the ticket panel width is dragged, remembered and survives a reload', async ({
  page,
  daemon,
}) => {
  await page.setViewportSize({ width: 1600, height: 800 });
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Wide ticket', needsPlanning: false });
  await page.goto('/board');

  const panel = await openTicket(page);
  await expect(panel).toBeVisible();
  const before = await width(panel);
  const handle = panel.getByRole('separator', { name: 'Resize the ticket panel' });
  const box = await handle.boundingBox();
  if (!box) throw new Error('the handle has no box');
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x - 150, y, { steps: 10 });
  await page.mouse.up();
  expect(Math.abs((await width(panel)) - (before + 150))).toBeLessThanOrEqual(2);
  const dragged = await width(panel);

  await page.reload();
  const reopened = await openTicket(page);
  await expect(reopened).toBeVisible();
  expect(Math.abs((await width(reopened)) - dragged)).toBeLessThanOrEqual(1);

  await reopened.getByRole('separator', { name: 'Resize the ticket panel' }).focus();
  await page.keyboard.press('Enter');
  await expect.poll(() => width(reopened)).toBeCloseTo(before, -1);
});

test('a board column width is dragged, remembered and leaves the card drag working', async ({
  page,
  daemon,
}) => {
  await page.setViewportSize({ width: 1600, height: 800 });
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Drag me', needsPlanning: false });
  await page.goto('/board');

  const backlog = page.getByRole('region', { name: 'Backlog' });
  await expect(backlog.getByRole('button', { name: /Drag me/ })).toBeVisible();
  const before = await width(backlog);
  const box = await backlog
    .getByRole('separator', { name: 'Resize the Backlog column' })
    .boundingBox();
  if (!box) throw new Error('the handle has no box');
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 120, y, { steps: 10 });
  await page.mouse.up();
  expect(Math.abs((await width(backlog)) - (before + 120))).toBeLessThanOrEqual(2);
  const dragged = await width(backlog);

  await page.reload();
  const reloaded = page.getByRole('region', { name: 'Backlog' });
  await expect(reloaded.getByRole('button', { name: /Drag me/ })).toBeVisible();
  expect(Math.abs((await width(reloaded)) - dragged)).toBeLessThanOrEqual(1);

  const card = reloaded.getByRole('button', { name: /Drag me/ });
  await card.dragTo(page.getByRole('region', { name: 'Planned' }));
  await expect(
    page.getByRole('region', { name: 'Planned' }).getByRole('button', { name: /Drag me/ }),
  ).toBeVisible();
});

test('a narrow window hides the column handle and shows every column one screen wide', async ({
  page,
  daemon,
}) => {
  await page.setViewportSize({ width: 1600, height: 800 });
  await seedProject(daemon);
  await page.goto('/board');

  const backlog = page.getByRole('region', { name: 'Backlog' });
  const box = await backlog
    .getByRole('separator', { name: 'Resize the Backlog column' })
    .boundingBox();
  if (!box) throw new Error('the handle has no box');
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 120, y, { steps: 10 });
  await page.mouse.up();

  await page.setViewportSize({ width: 600, height: 800 });
  await expect(backlog.getByRole('separator', { name: 'Resize the Backlog column' })).toHaveCount(
    0,
  );
  expect(Math.abs((await width(backlog)) - 600 * 0.85)).toBeLessThanOrEqual(2);
});
