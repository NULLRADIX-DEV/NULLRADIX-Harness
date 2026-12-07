import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

async function seedWords(daemon: Parameters<typeof seedProject>[0]) {
  const seed = await seedProject(daemon);
  const board = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}`;
  await daemon.api('POST', `${board}/tickets`, {
    title: 'Style the login',
    description: 'The quokka form should look calm.',
    acceptance: 'It looks calm',
  });
  await daemon.api('POST', `${board}/tickets`, {
    title: 'Build the prices',
    acceptance: 'Prices show',
  });
  await daemon.api('POST', '/api/v1/tickets/ARC-0002/comments', {
    body: 'The prices need a quokka rounding rule',
  });
  await daemon.api('POST', `${board}/notes`, { title: 'A quokka leaks memory', labels: [] });
  await daemon.api('POST', `/api/v1/projects/${seed.projectId}/questions`, {
    title: 'Which quokka store?',
  });
  return seed;
}

test('the search page finds text in every kind and opens the hits', async ({ page, daemon }) => {
  await seedWords(daemon);
  await page.goto('/search');
  await expect(page.getByRole('heading', { name: 'Search', level: 1 })).toBeVisible();

  await page.getByRole('searchbox', { name: 'Words to search for' }).fill('quokka');
  await expect(page).toHaveURL(/\/search\?q=quokka$/);
  for (const name of ['Tickets', 'Questions', 'Notes']) {
    await expect(page.getByRole('region', { name })).toBeVisible();
  }
  await expect(page.locator('mark').first()).toHaveText('quokka');

  await page.getByRole('region', { name: 'Questions' }).getByRole('link').click();
  await expect(page).toHaveURL(/\/questions\?question=ARC-Q0001/);
  await page.goBack();

  await page.getByRole('region', { name: 'Notes' }).getByRole('link').click();
  const notes = page.getByRole('dialog', { name: 'Notes on Main' });
  await expect(notes.getByText('A quokka leaks memory')).toBeVisible();
  await page.goBack();

  // the ticket found in a comment opens on that comment
  await page
    .getByRole('region', { name: 'Tickets' })
    .getByRole('link', { name: /Build the prices/ })
    .click();
  const panel = page.getByRole('dialog', { name: 'Ticket ARC-0002' });
  await expect(panel.getByRole('tab', { name: /Comments/ })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await expect(panel.locator('[aria-current="true"]')).toContainText('quokka rounding rule');
});

test('the filters live in the address and narrow the hits', async ({ page, daemon }) => {
  await seedWords(daemon);
  await page.goto('/search?q=quokka');
  await expect(page.getByRole('region', { name: 'Tickets' })).toBeVisible();

  await page.getByRole('button', { name: 'Filters' }).click();
  await page.getByRole('button', { name: 'Questions' }).click();
  await expect(page).toHaveURL(/kinds=ticket(,|%2C)note(,|%2C)run/);
  await expect(page.getByRole('region', { name: 'Questions' })).toBeHidden();
  await expect(page.getByRole('region', { name: 'Notes' })).toBeVisible();

  await page.reload();
  await expect(page.getByRole('region', { name: 'Notes' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Questions' })).toBeHidden();
});

test('words nobody wrote find nothing, and the logs search only on a click', async ({
  page,
  daemon,
}) => {
  await seedWords(daemon);
  await page.goto('/search?q=zyzzyva');
  await expect(page.getByText('Nothing found')).toBeVisible();

  const logs = page.getByRole('region', { name: 'Logs' });
  await expect(logs).toBeVisible();
  const logRequests: string[] = [];
  page.on('request', (request) => {
    if (request.url().includes('/api/v1/search/logs')) logRequests.push(request.url());
  });
  expect(logRequests).toHaveLength(0);
  await logs.getByRole('button', { name: 'Search the logs' }).click();
  await expect(logs.getByRole('status')).toBeVisible();
  expect(logRequests).toHaveLength(1);
});
