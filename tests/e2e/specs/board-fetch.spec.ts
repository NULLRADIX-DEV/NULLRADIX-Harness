import type { Page } from '@playwright/test';
import type { Daemon } from '../support/daemon';
import { expect, test } from '../support/fixtures';
import { list, record, text } from '../support/json';
import { seedProject } from '../support/seed';

async function cardTitles(daemon: Daemon, boardId: string): Promise<unknown[]> {
  const cards = list(await daemon.api('GET', `/api/v1/cards?boardId=${boardId}`), 'items');
  return cards.map((card) => record(card, 'a card')['title']);
}

function inColumn(page: Page, column: string, title: string) {
  return page
    .getByRole('region', { name: column })
    .getByRole('button', { name: new RegExp(title) });
}

test('a ticket is fetched from another board and leaves it', async ({ page, daemon }) => {
  const seed = await seedProject(daemon);
  const roadmap = await daemon.api('POST', `/api/v1/projects/${seed.projectId}/boards`, {
    name: 'Roadmap',
  });
  const roadmapId = text(roadmap, 'id');
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${roadmapId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Fetch me', needsPlanning: false });
  await daemon.api('POST', tickets, { title: 'Stay put', needsPlanning: false });

  await page.goto('/board');
  await expect(page.getByRole('button', { name: 'Board', exact: true })).toHaveText('ARC / Main');
  await page.getByRole('button', { name: 'Boards', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Fetch tickets from another board' }).click();

  const dialog = page.getByRole('dialog', { name: 'Fetch tickets from another board' });
  await expect(dialog.getByRole('combobox', { name: 'Source board' })).toHaveText('Roadmap');
  await dialog.getByRole('checkbox', { name: 'ARC-0001 Fetch me' }).check();
  await dialog.getByRole('button', { name: 'Fetch (1)' }).click();

  await expect(page.getByText('1 ticket fetched.')).toBeVisible();
  await expect(dialog).toBeHidden();
  await expect(inColumn(page, 'Backlog', 'Fetch me')).toBeVisible();
  expect(await cardTitles(daemon, seed.boardId)).toEqual(['Fetch me']);
  expect(await cardTitles(daemon, roadmapId)).toEqual(['Stay put']);
});
