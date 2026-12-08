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
  // the icons of the actions and of the toggle must neither move nor shrink with the collapse
  const actionIcons = [
    page.getByRole('button', { name: 'Search' }).locator('svg'),
    page.getByRole('button', { name: 'Manage boards' }).locator('svg'),
    sidebar(page).locator('.sidebar-toggle svg'),
  ];
  const actionsBefore = await Promise.all(actionIcons.map(box));
  await expect(sidebar(page).locator('.shell-brand')).toHaveText('NULLRADIX');

  await page.getByRole('button', { name: 'Collapse sidebar' }).click();
  await expect(page.getByRole('button', { name: 'Expand sidebar' })).toHaveAttribute(
    'aria-expanded',
    'false',
  );
  await expect.poll(async () => (await box(sidebar(page))).width).toBeLessThan(80);
  // the pill of the hover names the entry, so no tooltip repeats it
  await expect(nav.getByRole('link', { name: 'Inbox' })).not.toHaveAttribute('title');
  expect((await box(nav.getByRole('link', { name: 'Inbox' }).locator('svg'))).x).toBe(iconBefore.x);
  const actionsAfter = await Promise.all(actionIcons.map(box));
  expect(actionsAfter.map(({ x, width }) => ({ x, width }))).toEqual(
    actionsBefore.map(({ x, width }) => ({ x, width })),
  );
  await expect(sidebar(page).locator('.shell-brand svg')).toBeVisible();
  await expect(sidebar(page).getByRole('button', { name: /Daemon status/ })).toBeVisible();
  // labels and key hints fade out and stay inside the narrow bar
  const entries = ':is(.nav, .shell-actions, .shell-foot)';
  for (const hidden of await sidebar(page).locator(`${entries} :is(.nav-label, kbd)`).all()) {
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

async function collapse(page: Page): Promise<void> {
  await page.goto('/board');
  await page.getByRole('button', { name: 'Collapse sidebar' }).click();
  await expect.poll(async () => (await box(sidebar(page))).width).toBeLessThan(80);
  await page.mouse.move(900, 500);
}

test('the collapsed sidebar flows the entry under the pointer out as a pill', async ({ page }) => {
  await collapse(page);
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  const pill = sidebar(page).locator('.rail-pill-content:not(.is-ghost)');
  await expect(sidebar(page).locator('.rail-pill')).not.toHaveClass(/is-open/);

  await nav.getByRole('link', { name: 'Inbox' }).hover();
  await expect(pill).toHaveText('Inbox');
  await expect(pill).toBeVisible();
  const edge = await box(sidebar(page));
  await expect
    .poll(async () => {
      const shown = await box(pill);
      return shown.x + shown.width - (edge.x + edge.width);
    })
    .toBeGreaterThan(20);
  // the link keeps its name and the sidebar stays narrow
  await expect(nav.getByRole('link', { name: 'Inbox' })).toBeVisible();
  expect((await box(sidebar(page))).width).toBeLessThan(80);

  await nav.getByRole('link', { name: 'Board', exact: true }).hover();
  await expect(pill).toHaveText('Board');

  await nav.getByRole('link', { name: 'Inbox' }).hover();
  await expect(pill).toHaveText('Inbox');
  await pill.click();
  await expect(page).toHaveURL(/\/inbox/);

  await page.mouse.move(900, 500);
  await expect(sidebar(page).locator('.rail-pill')).not.toHaveClass(/is-open/);
});

test('the keyboard shows the pill too', async ({ page }) => {
  await collapse(page);
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  const pill = sidebar(page).locator('.rail-pill-content:not(.is-ghost)');
  await nav.getByRole('link', { name: 'Board', exact: true }).focus();
  await page.keyboard.press('Tab');
  await expect(nav.getByRole('link', { name: 'Inbox' })).toBeFocused();
  await expect(pill).toHaveText('Inbox');
  await page.keyboard.press('Escape');
  await expect(sidebar(page).locator('.rail-pill')).not.toHaveClass(/is-open/);
});

test('the icons setting keeps the plain collapsed sidebar', async ({ page, daemon }) => {
  await daemon.api('PATCH', '/api/v1/settings/interface', { railHover: 'icons' });
  await collapse(page);
  const link = page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', {
    name: 'Inbox',
  });
  await expect(link).toHaveAttribute('title', 'Inbox');
  await link.hover();
  await expect(sidebar(page).locator('.rail-pill')).toHaveCount(0);
  await expect(link).not.toHaveAttribute('data-rail-pill');
});

test('the usage dock sits in the foot and fits the collapsed bar', async ({ page }) => {
  await page.route('**/api/v1/settings/interface', async (route) => {
    const response = await route.fetch();
    const settings = (await response.json()) as object;
    await route.fulfill({ response, json: { ...settings, claudeUsage: true } });
  });
  await page.route('**/api/v1/accounts/usage', (route) =>
    route.fulfill({
      json: {
        enabled: true,
        items: [
          {
            accountId: '0190a0b0-0000-7000-8000-0000000000a1',
            slug: 'max',
            loggedIn: true,
            folder: '/accounts/max',
            usage: {
              available: true,
              reason: null,
              plan: 'max',
              fiveHour: { percent: 42, resetsAt: null },
              sevenDay: { percent: 7, resetsAt: null },
              fetchedAt: 1,
            },
          },
        ],
      },
    }),
  );
  await page.goto('/board');
  const dock = page.getByRole('region', { name: 'Claude usage' });
  const ring = dock.getByRole('link', { name: 'max: 5 hour window 42 %; week 7 %' });
  await expect(ring).toBeVisible();
  const toggle = page.getByRole('button', { name: 'Collapse sidebar' });
  expect((await box(toggle)).y).toBeLessThan((await box(dock)).y);

  await toggle.click();
  await expect.poll(async () => (await box(sidebar(page))).width).toBeLessThan(80);
  const bar = await box(sidebar(page));
  const shown = await box(ring);
  expect(shown.x).toBeGreaterThanOrEqual(bar.x);
  expect(shown.x + shown.width).toBeLessThanOrEqual(bar.x + bar.width);
});
