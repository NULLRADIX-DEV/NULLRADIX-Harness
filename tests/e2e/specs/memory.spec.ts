import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('an entry is written in a project area, found by search and archived', async ({
  page,
  daemon,
}) => {
  await seedProject(daemon);
  await daemon.api('POST', '/api/v1/memory', {
    kind: 'rule',
    title: 'Use pnpm',
    body: 'Run pnpm install before anything else.',
    scope: 'global',
  });

  await page.goto('/memory');
  await expect(page.getByRole('button', { name: /Use pnpm/ })).toBeVisible();

  await page
    .getByRole('navigation', { name: 'Memory areas' })
    .getByRole('button', { name: /ARC/ })
    .click();
  await expect(page.getByRole('button', { name: /Use pnpm/ })).toBeHidden();
  await page.getByRole('button', { name: 'New entry' }).click();
  const dialog = page.getByRole('dialog', { name: 'New memory entry' });
  await dialog.getByRole('textbox', { name: 'Title' }).fill('Ship small pull requests');
  await dialog.getByRole('textbox', { name: /Body/ }).fill('Small pull requests merge faster.');
  await dialog.getByRole('button', { name: 'Create' }).click();

  const article = page.getByRole('article', { name: /Ship small pull requests/ });
  await expect(article).toBeVisible();
  await expect(page).toHaveURL(/project=ARC/);

  await page.getByRole('searchbox', { name: 'Search memory' }).fill('merge');
  await expect(page.locator('mark').first()).toHaveText('merge');

  await article.getByRole('button', { name: 'Archive' }).click();
  await page.getByRole('tab', { name: 'Archived' }).click();
  await expect(page.getByRole('button', { name: /Ship small pull requests/ })).toBeVisible();
});
