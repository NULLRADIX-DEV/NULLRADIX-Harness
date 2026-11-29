import { expect, test } from '../support/fixtures';

const SECTIONS = [
  ['general', 'General'],
  ['appearance', 'Appearance'],
  ['themes', 'Themes'],
  ['snippets', 'CSS snippets'],
  ['projects', 'Projects'],
  ['accounts', 'Accounts'],
  ['customizations', 'Customizations'],
  ['dispatcher', 'Dispatcher'],
  ['security', 'Security'],
] as const;

test('every section opens from its address and from the navigation', async ({ page }) => {
  for (const [id, title] of SECTIONS) {
    await page.goto(`/settings#${id}`);
    await expect(page.getByRole('heading', { level: 2, name: title, exact: true })).toBeVisible();
  }
  await page.goto('/settings');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  for (const [id, title] of SECTIONS) {
    await nav.getByRole('link', { name: title, exact: true }).click();
    await expect(page).toHaveURL(new RegExp(`/settings#${id}$`));
    await expect(page.getByRole('heading', { level: 2, name: title, exact: true })).toBeFocused();
  }
});

test('a deep link survives a reload and the back button returns to the last section', async ({
  page,
}) => {
  await page.goto('/settings#dispatcher');
  await expect(page.getByRole('form', { name: 'Dispatcher configuration' })).toBeVisible();
  await page.reload();
  await expect(page.getByRole('form', { name: 'Dispatcher configuration' })).toBeVisible();

  await page.goto('/settings#projects');
  await expect(page.getByRole('heading', { level: 2, name: 'Projects' })).toBeVisible();
  await page.goBack();
  await expect(page.getByRole('heading', { level: 2, name: 'Dispatcher' })).toBeVisible();
});

test('the filter narrows the navigation and Enter opens the first match', async ({ page }) => {
  await page.goto('/settings');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await nav.getByRole('searchbox', { name: 'Filter settings' }).fill('catalog');
  await expect(nav.getByRole('link')).toHaveText(['Themes']);
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/#themes$/);
  await expect(page.getByRole('heading', { name: 'Theme catalog' })).toBeVisible();
});

test('the arrow keys walk the navigation', async ({ page }) => {
  await page.goto('/settings');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await nav.getByRole('link', { name: 'General' }).focus();
  await page.keyboard.press('ArrowDown');
  await expect(nav.getByRole('link', { name: 'Appearance' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('combobox', { name: 'Theme' })).toBeVisible();
});

test('the theme still styles the settings and a narrow window keeps one column', async ({
  page,
}) => {
  await page.goto('/settings#appearance');
  await expect(page.locator('html')).toHaveAttribute('data-theme-mode', 'nullradix');
  await page.getByRole('combobox', { name: 'Theme' }).selectOption({ label: 'Light' });
  await expect(page.locator('html')).toHaveAttribute('data-theme-mode', 'light');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');

  await page.setViewportSize({ width: 390, height: 844 });
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await expect(nav).toBeVisible();
  const navBox = await nav.boundingBox();
  const contentBox = await page.getByRole('region', { name: 'Appearance' }).boundingBox();
  expect(navBox).not.toBeNull();
  expect(contentBox).not.toBeNull();
  expect(contentBox?.y ?? 0).toBeGreaterThan((navBox?.y ?? 0) + (navBox?.height ?? 0) - 1);
  const overflow = await page.evaluate<number>(
    'document.documentElement.scrollWidth - document.documentElement.clientWidth',
  );
  expect(overflow).toBeLessThanOrEqual(0);
});
