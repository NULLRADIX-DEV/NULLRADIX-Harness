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

// The key the board stored for the Backlog column, or null.
async function storedAnchor(page: Page, boardId: string): Promise<string | null> {
  const { origins } = await page.context().storageState();
  const name = `nullradix-board-scroll-${boardId}`;
  const raw = origins.flatMap((origin) => origin.localStorage).find((item) => item.name === name);
  if (raw === undefined) return null;
  const record = JSON.parse(raw.value) as { columns: { backlog?: { key: string | null } } };
  return record.columns.backlog?.key ?? null;
}

// The key of the first card that reaches below the sticky head of the column.
async function firstVisible(column: Locator): Promise<string | null> {
  const head = await column.locator('.column-head').boundingBox();
  if (!head) return null;
  for (const card of await column.locator('[data-key]').all()) {
    const box = await card.boundingBox();
    if (box && box.y + box.height > head.y + head.height) return card.getAttribute('data-key');
  }
  return null;
}

// How far the head of the column covers the top of the card with this key, in pixels.
async function coveredByHead(column: Locator, key: string): Promise<number> {
  const head = await column.locator('.column-head').boundingBox();
  const card = await column.locator(`[data-key="${key}"]`).boundingBox();
  if (!head || !card) throw new Error('the head or the card has no box');
  return head.y + head.height - card.y;
}

test('a long column keeps its place after leaving the board and after a reload', async ({
  page,
  daemon,
}) => {
  await page.setViewportSize({ width: 1600, height: 800 });
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  for (let at = 1; at <= 60; at += 1) {
    await daemon.api('POST', tickets, { title: `Long ${String(at)}`, needsPlanning: false });
  }
  await page.goto('/board');

  const backlog = page.getByRole('region', { name: 'Backlog' });
  const first = backlog.getByRole('button', { name: /Long 1$/ });
  await expect(first).toBeVisible();
  await backlog.hover();
  await page.mouse.wheel(0, 2400);
  await expect(first).toHaveCount(0);
  await expect
    .poll(async () => {
      const stored = await storedAnchor(page, seed.boardId);
      return stored !== null && stored === (await firstVisible(backlog));
    })
    .toBe(true);
  const anchor = await firstVisible(backlog);
  if (anchor === null) throw new Error('no card is in view');

  const navigation = page.getByRole('navigation', { name: 'Main navigation' });
  await navigation.getByRole('link', { name: 'Dashboard' }).click();
  await expect(backlog).toHaveCount(0);
  await navigation.getByRole('link', { name: 'Board', exact: true }).click();
  await expect(backlog.locator(`[data-key="${anchor}"]`)).toBeVisible();
  await expect(first).toHaveCount(0);
  expect(await firstVisible(backlog)).toBe(anchor);
  expect(Math.abs(await coveredByHead(backlog, anchor))).toBeLessThanOrEqual(1);

  await page.reload();
  await expect(
    page.getByRole('region', { name: 'Backlog' }).locator(`[data-key="${anchor}"]`),
  ).toBeVisible();
  await expect(first).toHaveCount(0);
  const reloaded = page.getByRole('region', { name: 'Backlog' });
  expect(await firstVisible(reloaded)).toBe(anchor);
  expect(Math.abs(await coveredByHead(reloaded, anchor))).toBeLessThanOrEqual(1);
});
