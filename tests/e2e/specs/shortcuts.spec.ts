import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('G I goes to the inbox, ? shows the help and C opens the new ticket dialog on the board', async ({
  page,
  daemon,
}) => {
  await seedProject(daemon);
  await page.goto('/board');
  await expect(page.getByRole('heading', { level: 1, name: 'ARC board' })).toBeVisible();

  await page.keyboard.press('g');
  await page.keyboard.press('i');
  await expect(page).toHaveURL(/\/inbox$/);
  await expect(page.getByRole('heading', { level: 1, name: 'Inbox' })).toBeVisible();

  await page.keyboard.press('?');
  const help = page.getByRole('dialog', { name: 'Keyboard shortcuts' });
  await expect(help).toBeVisible();
  await expect(help.getByText('Search and commands', { exact: true })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(help).toBeHidden();

  await page.keyboard.press('c');
  await expect(page).toHaveURL(/\/board/);
  await expect(page.getByRole('dialog', { name: /New ticket/ })).toBeVisible();
});
