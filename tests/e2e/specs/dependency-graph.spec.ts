import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('a dependency is picked in the panel and the graph opens its tickets', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Serve the API' });
  await daemon.api('POST', tickets, { title: 'Show the board', dependsOn: ['ARC-1'] });
  await daemon.api('POST', tickets, { title: 'Write the docs' });
  await page.goto('/board');

  const card = (title: string) => page.getByRole('button', { name: new RegExp(title) }).first();
  await card('Write the docs').click();
  const docs = page.getByRole('dialog', { name: 'Ticket ARC-0003' });
  const section = docs.getByRole('region', { name: 'Dependencies' });
  await section.getByRole('button', { name: '+ Dependency' }).click();
  await section.getByRole('combobox', { name: 'Find a dependency' }).fill('arc-2');
  await expect(section.getByRole('option', { name: /ARC-0002/ })).toBeVisible();
  await page.keyboard.press('Enter');
  await expect(section.getByRole('button', { name: 'Remove ARC-0002' })).toBeVisible();

  // the base now comes before both; picking either of them would close a cycle
  await docs.getByRole('button', { name: 'Close' }).click();
  await card('Serve the API').click();
  const base = page.getByRole('dialog', { name: 'Ticket ARC-0001' });
  const baseSection = base.getByRole('region', { name: 'Dependencies' });
  await baseSection.getByRole('button', { name: '+ Dependency' }).click();
  await expect(baseSection.getByRole('option', { name: /ARC-0003/ })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  await page.keyboard.press('Escape');
  await baseSection.getByRole('button', { name: 'Show graph' }).click();

  const graph = page.getByRole('dialog', { name: 'Dependencies' });
  await expect(graph.getByText('3 tickets')).toBeVisible();
  // the path of a ticket ends in the ticket; the board shows the whole chain
  await expect(graph.getByText(/Critical path: 1 open/)).toBeVisible();
  await graph.getByRole('group', { name: 'Scope' }).getByRole('button', { name: 'Board' }).click();
  await expect(graph.getByText(/Critical path: 3 open/)).toBeVisible();
  await graph.getByRole('button', { name: 'Zoom to 100 %' }).click();
  await graph.getByRole('button', { name: /^ARC-0003 Write the docs/ }).click();
  await expect(page.getByRole('dialog', { name: 'Ticket ARC-0003' })).toBeVisible();
  await expect(graph).toBeHidden();

  await page
    .getByRole('dialog', { name: 'Ticket ARC-0003' })
    .getByRole('button', { name: 'Close' })
    .click();
  await page.getByRole('button', { name: 'Dependencies', exact: true }).click();
  await expect(graph.getByText('3 tickets')).toBeVisible();
});
