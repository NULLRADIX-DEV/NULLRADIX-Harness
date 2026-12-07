import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('the palette finds text the titles do not hold and leads to the search page', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const board = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}`;
  await daemon.api('POST', `${board}/tickets`, {
    title: 'Style the login',
    description: 'The quokka form should look calm.',
    acceptance: 'It looks calm',
  });
  await daemon.api('POST', `${board}/notes`, { title: 'A quokka leaks memory', labels: [] });
  await page.goto('/inbox');
  // the shortcut listens only once the shell is there
  await expect(page.getByRole('navigation', { name: 'Main navigation' })).toBeVisible();

  await page.keyboard.press('Control+K');
  const palette = page.getByRole('dialog', { name: 'Search and commands' });
  await expect(palette).toBeVisible();
  const field = palette.getByRole('combobox');
  await field.fill('quokka');

  const found = palette.getByRole('group', { name: 'Found in text' });
  await expect(found.getByRole('option')).toHaveCount(2);
  await expect(found.locator('mark').first()).toHaveText('quokka');
  const everywhere = palette.getByRole('option', { name: 'Search everywhere for "quokka"' });
  await expect(everywhere).toBeVisible();

  await found.getByRole('option', { name: /Style the login/ }).click();
  await expect(palette).toBeHidden();
  await expect(page.getByRole('textbox', { name: 'Title' })).toHaveValue('Style the login');

  await page.keyboard.press('Control+K');
  await palette.getByRole('combobox').fill('quokka');
  await palette.getByRole('option', { name: 'Search everywhere for "quokka"' }).click();
  await expect(page).toHaveURL(/\/search\?q=quokka$/);
  await expect(page.getByRole('region', { name: 'Notes' })).toBeVisible();
});
