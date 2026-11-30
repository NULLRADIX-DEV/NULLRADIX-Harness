import type { Locator, Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';

async function box(locator: Locator) {
  const found = await locator.boundingBox();
  if (!found) throw new Error('not rendered');
  return found;
}

function sidebar(page: Page): Locator {
  return page.locator('aside.shell-sidebar');
}

test.use({ viewport: { width: 1280, height: 800 } });

test('the sidebar sits on the left edge with every item on one line', async ({ page }) => {
  await page.goto('/board');
  expect((await box(sidebar(page))).x).toBe(0);
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  const icons = [
    ...(await nav.locator('a svg').all()),
    page.getByRole('button', { name: 'Manage boards' }).locator('svg'),
    page.getByRole('button', { name: 'Collapse sidebar' }).locator('svg'),
  ];
  const lefts = await Promise.all(icons.map(async (icon) => (await box(icon)).x));
  expect(new Set(lefts).size).toBe(1);
  const labels = [
    nav.getByText('Board', { exact: true }),
    page.getByRole('button', { name: 'Manage boards' }).getByText('Manage boards'),
    sidebar(page).locator('.shell-brand'),
  ];
  const starts = await Promise.all(labels.map(async (label) => (await box(label)).x));
  expect(new Set(starts).size).toBe(1);
});

test('the sidebar collapses to icons and remembers it', async ({ page }) => {
  await page.goto('/board');
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  const iconBefore = await box(nav.getByRole('link', { name: 'Inbox' }).locator('svg'));
  await expect(sidebar(page).locator('.shell-brand')).toHaveText('NULLRADIX');

  await page.getByRole('button', { name: 'Collapse sidebar' }).click();
  const narrow = await box(sidebar(page));
  expect(narrow.width).toBeLessThan(80);
  await expect(nav.getByRole('link', { name: 'Inbox' })).toHaveAttribute('title', 'Inbox');
  expect((await box(nav.getByRole('link', { name: 'Inbox' }).locator('svg'))).x).toBe(iconBefore.x);
  await expect(sidebar(page).locator('.shell-brand svg')).toBeVisible();
  await expect(sidebar(page).getByRole('button', { name: /Daemon status/ })).toBeVisible();

  await page.reload();
  await expect(page.getByRole('button', { name: 'Expand sidebar' })).toBeVisible();
  await nav.getByRole('link', { name: 'Settings' }).click();
  await expect(page).toHaveURL(/\/settings/);

  await page.locator('body').press('Control+b');
  await expect(page.getByRole('button', { name: 'Collapse sidebar' })).toBeVisible();
  expect((await box(sidebar(page))).width).toBeGreaterThan(200);
});
