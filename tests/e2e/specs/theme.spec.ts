import { expect, test } from '../support/fixtures';

test('the chosen theme applies at once and survives a reload', async ({ page }) => {
  const root = page.locator('html');
  await page.goto('/settings#appearance');
  await expect(root).toHaveAttribute('data-theme', 'dark');

  await page.getByRole('radio', { name: 'Light' }).check();
  await expect(root).toHaveAttribute('data-theme', 'light');

  await page.reload();
  await expect(root).toHaveAttribute('data-theme', 'light');
  await expect(page.getByRole('radio', { name: 'Light' })).toBeChecked();

  await page.getByRole('radio', { name: 'Dark', exact: true }).check();
  await expect(root).toHaveAttribute('data-theme', 'dark');
});
