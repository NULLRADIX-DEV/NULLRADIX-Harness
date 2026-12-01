import type { Locator, Page } from '@playwright/test';
import type { Daemon } from '../support/daemon';
import { expect, test } from '../support/fixtures';
import { record } from '../support/json';
import { seedProject } from '../support/seed';

const LONG = Array.from(
  { length: 80 },
  (_, line) => `Paragraph ${String(line + 1)} of the description.`,
).join('\n\n');

async function openLongTicket(page: Page, daemon: Daemon): Promise<Locator> {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Long ticket', needsPlanning: false });
  const created = record(await daemon.api('GET', '/api/v1/tickets/ARC-0001'), 'the ticket');
  await daemon.api('PATCH', '/api/v1/tickets/ARC-0001', {
    version: record(created['ticket'], 'ticket')['version'],
    description: LONG,
  });
  await page.goto('/board');
  await page
    .getByRole('region', { name: 'Backlog' })
    .getByRole('button', { name: /Long ticket/ })
    .click();
  const panel = page.getByRole('dialog', { name: 'Ticket ARC-0001' });
  await expect(panel.getByText('Paragraph 80 of the description.')).toBeAttached();
  return panel;
}

async function top(node: Locator): Promise<number> {
  const box = await node.boundingBox();
  if (!box) throw new Error('the node has no box');
  return box.y;
}

interface Scroller {
  scrollTop: number;
}

async function scroll(node: Locator): Promise<number> {
  return node.evaluate((element) => {
    const scroller = element as unknown as Scroller;
    scroller.scrollTop = 600;
    return scroller.scrollTop;
  });
}

test('the header and the side stay in place while the main column scrolls', async ({
  page,
  daemon,
}) => {
  await page.setViewportSize({ width: 1400, height: 700 });
  const panel = await openLongTicket(page, daemon);
  const head = panel.locator('.db-panel-head');
  const side = panel.locator('.db-panel-side');
  const main = panel.locator('.db-panel-main');
  const last = panel.getByText('Paragraph 80 of the description.');
  const before = [await top(head), await top(side), await top(last)];

  expect(await scroll(main)).toBeGreaterThan(0);

  expect(await top(head)).toBe(before[0]);
  expect(await top(side)).toBe(before[1]);
  expect(await top(last)).toBeLessThan(before[2] ?? 0);
  await expect(panel.getByRole('button', { name: 'Close' })).toBeInViewport();
});

test('a narrow panel keeps the header and scrolls the rest together', async ({ page, daemon }) => {
  await page.setViewportSize({ width: 800, height: 700 });
  const panel = await openLongTicket(page, daemon);
  const head = panel.locator('.db-panel-head');
  const side = panel.locator('.db-panel-side');
  const body = panel.locator('.db-panel-body');
  const before = [await top(head), await top(side)];

  expect(await scroll(body)).toBeGreaterThan(0);

  expect(await top(head)).toBe(before[0]);
  expect(await top(side)).toBeLessThan(before[1] ?? 0);
});
