import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';

function stepOf(page: Page, title: string) {
  return page.getByRole('listitem').filter({ has: page.getByRole('heading', { name: title }) });
}

test('a fresh install opens the guide, and a new board checks its step off', async ({ page }) => {
  await page.goto('/');
  await expect(page).toHaveURL(/\/setup$/);
  await expect(page.getByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
  const board = stepOf(page, 'Create a project and a board');
  await expect(board).toContainText('To do');
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  await expect(nav.getByRole('link', { name: 'Get started' })).toBeVisible();

  await board.getByRole('link', { name: 'New board' }).click();
  await expect(page).toHaveURL(/\/board/);
  const create = page.getByRole('dialog', { name: 'New board' });
  await create.getByLabel('Project key').fill('arc');
  await create.getByLabel('Project name').fill('Arches');
  await create.getByLabel('Board name').fill('Main');
  await create.getByRole('button', { name: 'Create board' }).click();
  await expect(page.getByText(/^Board Main created\./)).toBeVisible();

  await nav.getByRole('link', { name: 'Get started' }).click();
  await expect(page).toHaveURL(/\/setup$/);
  await expect(board).toContainText('Done');
  await expect(stepOf(page, 'Link a repository')).toContainText('To do');
});

test('hiding the guide leads the root to the board from then on', async ({ page, daemon }) => {
  // the plugin prompt would cover the board once the guide is hidden
  await daemon.api('PATCH', '/api/v1/settings/interface', { pluginPromptDismissed: true });
  await page.goto('/setup');
  await page.getByRole('button', { name: 'Hide this guide' }).click();
  await expect(page).toHaveURL(/\/board$/);
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  await expect(nav.getByRole('link', { name: 'Settings' })).toBeVisible();
  await expect(nav.getByRole('link', { name: 'Get started' })).toHaveCount(0);

  await page.goto('/');
  await expect(page).toHaveURL(/\/board$/);

  await page.goto('/settings#general');
  await page.getByRole('button', { name: 'Show the get started guide' }).click();
  await expect(page).toHaveURL(/\/setup$/);
  await expect(nav.getByRole('link', { name: 'Get started' })).toBeVisible();
});
