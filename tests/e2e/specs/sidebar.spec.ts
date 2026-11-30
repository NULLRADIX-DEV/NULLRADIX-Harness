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

const GUTTER = 40;

test.use({ viewport: { width: 1920, height: 1080 } });

test('every sidebar item starts on one line', async ({ page }) => {
  await page.goto('/board');
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  const icons = [
    ...(await nav.locator('a svg').all()),
    page.getByRole('button', { name: 'Search' }).locator('svg'),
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

test('a page starts right next to the sidebar in a wide window', async ({ page }) => {
  for (const path of ['/settings', '/inbox', '/sessions']) {
    await page.goto(path);
    const heading = page.getByRole('heading', { level: 1 });
    await expect(heading).toBeVisible();
    const edge = await box(sidebar(page));
    expect((await box(heading)).x, path).toBe(edge.x + edge.width + GUTTER);
  }
});

test('the sidebar collapses to icons and remembers it', async ({ page }) => {
  await page.goto('/board');
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  const iconBefore = await box(nav.getByRole('link', { name: 'Inbox' }).locator('svg'));
  await expect(sidebar(page).locator('.shell-brand')).toHaveText('NULLRADIX');

  await page.getByRole('button', { name: 'Collapse sidebar' }).click();
  await expect(page.getByRole('button', { name: 'Expand sidebar' })).toHaveAttribute(
    'aria-expanded',
    'false',
  );
  await expect.poll(async () => (await box(sidebar(page))).width).toBeLessThan(80);
  await expect(nav.getByRole('link', { name: 'Inbox' })).toHaveAttribute('title', 'Inbox');
  expect((await box(nav.getByRole('link', { name: 'Inbox' }).locator('svg'))).x).toBe(iconBefore.x);
  await expect(sidebar(page).locator('.shell-brand svg')).toBeVisible();
  await expect(sidebar(page).getByRole('button', { name: /Daemon status/ })).toBeVisible();
  // labels and key hints fade out and stay inside the narrow bar
  for (const hidden of await sidebar(page).locator('.nav-label, kbd').all()) {
    await expect(hidden).toHaveCSS('opacity', '0');
  }

  await page.reload();
  await expect(page.getByRole('button', { name: 'Expand sidebar' })).toBeVisible();
  await nav.getByRole('link', { name: 'Settings' }).click();
  await expect(page).toHaveURL(/\/settings/);

  await page.locator('body').press('Control+b');
  await expect(page.getByRole('button', { name: 'Collapse sidebar' })).toBeVisible();
  await expect.poll(async () => (await box(sidebar(page))).width).toBeGreaterThan(200);
});

test('a laptop width starts with the icons and a narrow window keeps its labels', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/board');
  await expect(page.getByRole('button', { name: 'Expand sidebar' })).toBeVisible();

  await page.setViewportSize({ width: 900, height: 800 });
  await expect(page.getByRole('button', { name: /sidebar/ })).toHaveCount(0);
  await expect(sidebar(page).locator('.shell-brand')).toHaveText('NULLRADIX');
  await expect(
    page.getByRole('navigation', { name: 'Main navigation' }).getByText('Inbox'),
  ).toBeVisible();
});
