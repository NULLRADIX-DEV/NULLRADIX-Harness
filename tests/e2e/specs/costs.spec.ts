import { expect, test } from '../support/fixtures';

test('the palette opens the costs page and the range keeps its days in the address', async ({
  page,
}) => {
  await page.goto('/inbox');
  await page.keyboard.press('Control+K');
  const palette = page.getByRole('dialog', { name: 'Search and commands' });
  await expect(palette).toBeVisible();
  await palette.getByRole('combobox').fill('costs');
  await page.keyboard.press('Enter');
  await expect(palette).toBeHidden();

  await expect(page).toHaveURL(/\/costs$/);
  await expect(page.getByRole('heading', { name: 'Costs', level: 1 })).toBeVisible();
  await expect(page.getByRole('radio', { name: 'This month' })).toBeChecked();

  await page.getByRole('radio', { name: 'Last 30 days' }).click();
  await expect(page).toHaveURL(/\/costs\?from=\d{4}-\d{2}-\d{2}&to=\d{4}-\d{2}-\d{2}$/);

  await page.getByRole('radio', { name: 'Custom' }).click();
  await expect(page.getByLabel('From', { exact: true })).toBeVisible();
  await expect(page.getByLabel('To', { exact: true })).toBeVisible();
});
