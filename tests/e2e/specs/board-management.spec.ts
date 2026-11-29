import type { Page } from '@playwright/test';
import type { Daemon } from '../support/daemon';
import { expect, test } from '../support/fixtures';
import { list, record, text } from '../support/json';

async function boards(daemon: Daemon): Promise<Record<string, unknown>[]> {
  return list(await daemon.api('GET', '/api/v1/boards'), 'items').map((item) =>
    record(item, 'a board'),
  );
}

async function boardsMenu(page: Page, item: string): Promise<void> {
  await page.getByRole('button', { name: 'Boards', exact: true }).click();
  await page.getByRole('menuitem', { name: item }).click();
}

function shownBoard(page: Page) {
  return page.getByRole('combobox', { name: 'Board' }).locator('option:checked');
}

test('boards are created, renamed and deleted in the app', async ({ page, daemon }) => {
  await page.goto('/board');
  await expect(page.getByRole('heading', { name: 'No board yet' })).toBeVisible();

  // the first board brings its project along
  await page.getByRole('button', { name: 'New board' }).click();
  const create = page.getByRole('dialog', { name: 'New board' });
  await create.getByLabel('Project key').fill('arc');
  await create.getByLabel('Project name').fill('Arches');
  await create.getByLabel('Board name').fill('Main');
  await create.getByRole('button', { name: 'Create board' }).click();
  await expect(page.getByText(/^Board Main created\./)).toBeVisible();
  await expect(shownBoard(page)).toHaveText('Main');

  // a later board joins the project of the shown one and takes over the page
  await boardsMenu(page, 'New board');
  await expect(create.getByRole('combobox', { name: 'Project' })).toHaveValue(/.+/);
  await create.getByLabel('Board name').fill('Roadmap');
  await create.getByRole('button', { name: 'Create board' }).click();
  await expect(shownBoard(page)).toHaveText('Roadmap');
  const roadmap = (await boards(daemon)).find((entry) => entry['name'] === 'Roadmap');
  expect(roadmap?.['projectKey']).toBe('ARC');

  await boardsMenu(page, 'Rename board');
  const rename = page.getByRole('dialog', { name: 'Rename Roadmap' });
  await rename.getByLabel('Name').fill('Plan');
  await rename.getByRole('button', { name: 'Rename' }).click();
  await expect(page.getByText('Board renamed to Plan.')).toBeVisible();
  await expect(shownBoard(page)).toHaveText('Plan');

  const projectId = text(roadmap, 'projectId');
  const boardId = text(roadmap, 'id');
  await daemon.api('POST', `/api/v1/projects/${projectId}/boards/${boardId}/tickets`, {
    title: 'Write the plan',
  });

  // the confirmation names the board and counts its tickets, open ones need a tick
  await boardsMenu(page, 'Delete board');
  const remove = page.getByRole('alertdialog', { name: 'Delete Plan' });
  await expect(remove.getByText(/Its 1 ticket goes with it\./)).toBeVisible();
  const confirm = remove.getByRole('button', { name: 'Delete board' });
  await expect(confirm).toBeDisabled();
  await remove.getByLabel('Delete the open ticket too.').check();
  await confirm.click();

  await expect(page.getByText('Board Plan deleted with 1 ticket.')).toBeVisible();
  await expect(shownBoard(page)).toHaveText('Main');
  const left = await boards(daemon);
  expect(left.map((entry) => entry['name'])).toEqual(['Main']);
  expect(list(await daemon.api('GET', '/api/v1/tickets'), 'items')).toHaveLength(0);
});
