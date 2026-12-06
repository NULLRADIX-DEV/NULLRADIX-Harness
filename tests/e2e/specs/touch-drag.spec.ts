import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test.use({ hasTouch: true });

function inColumn(page: Page, column: string, title: string) {
  return page
    .getByRole('region', { name: column })
    .getByRole('button', { name: new RegExp(title) });
}

async function centre(page: Page, name: string) {
  const box = await page.getByRole('region', { name }).boundingBox();
  if (box === null) throw new Error(`no box for ${name}`);
  return { x: box.x + box.width / 2, y: box.y + Math.min(box.height / 2, 240) };
}

test('a long press drags a card to another column by touch', async ({ page, daemon }) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Touch me', needsPlanning: false });
  await page.goto('/board');
  const card = inColumn(page, 'Backlog', 'Touch me');
  await expect(card).toBeVisible();
  const from = await card.boundingBox();
  if (from === null) throw new Error('no box for the card');
  const start = { x: from.x + from.width / 2, y: from.y + from.height / 2 };
  const target = await centre(page, 'Planned');

  const touch = await page.context().newCDPSession(page);
  await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [start] });
  // the drop look shows once the hold has fired
  await expect(page.getByRole('region', { name: 'Backlog' })).toHaveAttribute(
    'data-drop',
    'source',
  );
  for (let step = 1; step <= 5; step += 1) {
    const at = {
      x: start.x + ((target.x - start.x) * step) / 5,
      y: start.y + ((target.y - start.y) * step) / 5,
    };
    await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [at] });
  }
  await expect(page.getByRole('region', { name: 'Planned' })).toHaveAttribute('data-drop', 'over');
  await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });

  await expect(inColumn(page, 'Planned', 'Touch me')).toBeVisible();
  await expect(page.getByText('ARC-0001 moved to Planned').first()).toBeVisible();
  await expect(inColumn(page, 'Backlog', 'Touch me')).toHaveCount(0);
  await expect(page.getByRole('dialog')).toHaveCount(0);

  await page.reload();
  await expect(inColumn(page, 'Planned', 'Touch me')).toBeVisible();
  await expect(inColumn(page, 'Backlog', 'Touch me')).toHaveCount(0);
});
