import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('the nav counts follow the daemon without a reload', async ({ page, daemon }) => {
  const seed = await seedProject(daemon);
  await page.goto('/dashboard');
  const inbox = page.getByRole('link', { name: 'Inbox' });
  const questions = page.getByRole('link', { name: 'Questions' });
  await expect(inbox.locator('.nav-count')).toHaveCount(0);

  await daemon.api('POST', `/api/v1/projects/${seed.projectId}/questions`, {
    title: 'Which store?',
    options: [{ title: 'File', text: 'one JSON file' }],
  });
  await expect(inbox.locator('.nav-count')).toHaveText('1');
  await expect(questions.locator('.nav-count')).toHaveText('1');

  await daemon.api('POST', `/api/v1/projects/${seed.projectId}/questions`, {
    title: 'Which queue?',
    options: [{ title: 'Memory', text: 'in process' }],
  });
  await expect(inbox.locator('.nav-count')).toHaveText('2');
  await expect(inbox).toHaveAccessibleDescription('2 waiting');
});
