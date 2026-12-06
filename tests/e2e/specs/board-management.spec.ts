import type { Page } from '@playwright/test';
import type { Daemon } from '../support/daemon';
import { expect, test } from '../support/fixtures';
import { list, record, text } from '../support/json';
import { seedProject } from '../support/seed';
import { join } from 'node:path';
import { mkdir, writeFile } from 'node:fs/promises';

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
  return page.getByRole('button', { name: 'Board', exact: true });
}

// Opens the board switcher, searches for the board and picks it.
async function switchTo(page: Page, name: string): Promise<void> {
  await shownBoard(page).click();
  const popover = page.getByRole('dialog', { name: 'Choose board' });
  await popover.getByRole('searchbox', { name: 'Search projects and boards' }).fill(name);
  await popover.getByRole('button', { name: new RegExp(`^${name} `) }).click();
  await expect(popover).toBeHidden();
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
  await expect(shownBoard(page)).toHaveText('ARC / Main');

  // a later board joins the project of the shown one and takes over the page
  await boardsMenu(page, 'New board');
  await expect(create.getByRole('combobox', { name: 'Project' })).toHaveText('ARC - Arches');
  await create.getByLabel('Board name').fill('Roadmap');
  await create.getByRole('button', { name: 'Create board' }).click();
  await expect(shownBoard(page)).toHaveText('ARC / Roadmap');
  const roadmap = (await boards(daemon)).find((entry) => entry['name'] === 'Roadmap');
  expect(roadmap?.['projectKey']).toBe('ARC');

  // the switcher picks any board of any project by search
  await switchTo(page, 'Main');
  await expect(shownBoard(page)).toHaveText('ARC / Main');
  await switchTo(page, 'Roadmap');
  await expect(shownBoard(page)).toHaveText('ARC / Roadmap');

  await boardsMenu(page, 'Rename board');
  const rename = page.getByRole('dialog', { name: 'Rename Roadmap' });
  await rename.getByLabel('Name').fill('Plan');
  await rename.getByRole('button', { name: 'Rename' }).click();
  await expect(page.getByText('Board renamed to Plan.')).toBeVisible();
  await expect(shownBoard(page)).toHaveText('ARC / Plan');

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
  await expect(shownBoard(page)).toHaveText('ARC / Main');
  const left = await boards(daemon);
  expect(left.map((entry) => entry['name'])).toEqual(['Main']);
  expect(list(await daemon.api('GET', '/api/v1/tickets'), 'items')).toHaveLength(0);
});

test('the boards of every project are managed from any page', async ({ page, daemon }) => {
  await seedProject(daemon);
  const repository = join(daemon.work, 'arches');
  await mkdir(repository, { recursive: true });
  await writeFile(join(repository, 'README.md'), '# Arches\n');
  await daemon.git(repository, ['init', '-q', '-b', 'main']);

  await page.goto('/sessions');
  await page.getByRole('button', { name: 'Manage boards' }).click();
  const manager = page.getByRole('dialog', { name: 'Manage boards' });
  const arc = manager.getByRole('region', { name: 'Project ARC' });
  await expect(arc.getByText('1 board, 0 open')).toBeVisible();

  await arc.getByRole('button', { name: 'New board in ARC' }).click();
  await page.getByRole('dialog', { name: 'New board' }).getByLabel('Board name').fill('Roadmap');
  await page.getByRole('button', { name: 'Create board' }).click();
  await expect(manager.getByText(/^Board Roadmap created./)).toBeVisible();

  await arc.getByRole('button', { name: 'Rename Main' }).click();
  await page.getByRole('dialog', { name: 'Rename Main' }).getByLabel('Name').fill('Core');
  await page.getByRole('button', { name: 'Rename', exact: true }).click();
  await expect(manager.getByText('Board renamed to Core.')).toBeVisible();

  // the folder is typed as pasted, quotes and all
  await arc.getByRole('button', { name: 'Repository of Core' }).click();
  const binding = page.getByRole('dialog', { name: 'Repository of Core' });
  await binding.getByRole('textbox', { name: 'Folder in the checkout' }).fill(`"${repository}"`);
  await binding.getByRole('button', { name: 'Set repository' }).click();
  await expect(manager.getByText('Repository of Core set.')).toBeVisible();
  const core = (await boards(daemon)).find((entry) => entry['name'] === 'Core');
  expect(core?.['repositoryName']).toBe('arches');

  await arc.getByRole('button', { name: 'Delete Roadmap' }).click();
  const remove = page.getByRole('alertdialog', { name: 'Delete Roadmap' });
  await expect(remove.getByRole('button', { name: 'Cancel' })).toBeFocused();
  await remove.getByRole('button', { name: 'Delete board' }).click();
  await expect(manager.getByText('Board Roadmap deleted with 0 tickets.')).toBeVisible();
  expect((await boards(daemon)).map((entry) => entry['name'])).toEqual(['Core']);

  await page.keyboard.press('Escape');
  await expect(manager).toBeHidden();
});
