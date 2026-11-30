import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('a question asked from a ticket holds it and gets linked', async ({ page, daemon }) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Login page', acceptance: 'Users can log in' });
  await daemon.api('POST', tickets, { title: 'Logout', acceptance: 'Users can log out' });
  await daemon.api('POST', `/api/v1/projects/${seed.projectId}/questions`, {
    title: 'Which host?',
  });

  await page.goto('/board?ticket=ARC-0001');
  const panel = page.getByRole('dialog', { name: 'Ticket ARC-0001' });
  await panel.getByRole('tab', { name: 'Questions' }).click();
  await panel.getByRole('button', { name: 'Ask a question' }).click();
  const dialog = page.getByRole('dialog', { name: 'Ask about ARC-0001' });
  await expect(dialog.getByLabel('Tickets')).toHaveValue('ARC-0001');
  await dialog.getByLabel('Title').fill('Which store?');
  await dialog.getByRole('combobox', { name: 'Tags' }).fill('storage');
  await dialog.getByRole('button', { name: 'Ask' }).click();

  await expect(panel.getByRole('tab', { name: 'Questions (1)' })).toBeVisible();
  await panel.getByRole('link', { name: /ARC-Q0002 Which store\?/ }).click();

  const rail = page.getByRole('complementary', { name: 'Links and details' });
  await rail.getByLabel('Add a ticket').fill('arc-2');
  await rail.getByRole('region', { name: 'Tickets' }).getByRole('button', { name: 'Add' }).click();
  await expect(rail.getByRole('link', { name: /ARC-0002 Logout/ })).toBeVisible();
  await rail.getByLabel('Add a dependency').fill('ARC-Q1');
  await rail
    .getByRole('region', { name: 'Depends on' })
    .getByRole('button', { name: 'Add' })
    .click();
  await expect(rail.getByRole('link', { name: 'ARC-Q0001' })).toBeVisible();
  await expect(rail.getByText('still open')).toBeVisible();

  const held = JSON.stringify(await daemon.api('GET', '/api/v1/tickets/ARC-2'));
  expect(held).toContain('ARC-Q0002');
  const question = JSON.stringify(await daemon.api('GET', '/api/v1/questions/ARC-Q2'));
  expect(question).toContain('"dependsOn":["ARC-Q0001"]');
  expect(question).toContain('"tags":["storage"]');
});
