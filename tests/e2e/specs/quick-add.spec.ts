import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('two tickets are added to Backlog from the column composer', async ({ page, daemon }) => {
  await seedProject(daemon);
  await page.goto('/board');
  const backlog = page.getByRole('region', { name: 'Backlog' });

  await backlog.getByRole('button', { name: 'Add ticket to Backlog' }).click();
  const input = backlog.getByRole('textbox', { name: 'New ticket in Backlog' });
  await input.fill('First quick ticket');
  await input.press('Enter');
  await expect(backlog.getByRole('button', { name: /First quick ticket/ })).toBeVisible();
  await expect(input).toHaveValue('');

  await input.fill('Second quick ticket');
  await input.press('Enter');
  await expect(backlog.getByRole('button', { name: /Second quick ticket/ })).toBeVisible();
  await expect(backlog.getByRole('button', { name: /First quick ticket/ })).toBeVisible();

  await input.press('Escape');
  await expect(input).toHaveCount(0);
});
