import { expect, test } from '../support/fixtures';
import { record } from '../support/json';
import { seedProject } from '../support/seed';

test('a label field offers the labels in use and the dispatcher keywords and takes new ones', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  await daemon.api('POST', `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`, {
    title: 'Serve the prices',
    labels: ['backend'],
  });
  await page.goto('/board');

  await page.getByRole('button', { name: 'New ticket' }).click();
  const dialog = page.getByRole('dialog', { name: /New ticket/ });
  await dialog.getByLabel('Title').fill('Show the prices');
  const labels = dialog.getByRole('combobox', { name: 'Labels' });
  const list = dialog.getByRole('listbox', { name: 'Labels' });
  await labels.pressSequentially('back');
  await expect(labels).toHaveAttribute('aria-expanded', 'true');
  await expect(list.getByRole('option')).toHaveText(['backend']);
  await labels.press('ArrowDown');
  await expect(labels).toHaveAttribute('aria-activedescendant', /.+/);
  await labels.press('Enter');
  await expect(labels).toHaveValue('backend, ');

  await labels.pressSequentially('profile:l');
  await expect(list.getByRole('option')).toHaveText(['profile:large']);
  await labels.press('Escape');
  await expect(list).toBeHidden();
  await expect(dialog).toBeVisible();
  await labels.press('ArrowDown');
  await list.getByRole('option', { name: 'profile:large' }).click();
  await expect(labels).toHaveValue('backend, profile:large, ');
  await expect(labels).toBeFocused();

  await labels.pressSequentially('release-blocker');
  await expect(list).toBeHidden();
  await expect(labels).toHaveAccessibleDescription('new');
  await expect(dialog.getByText('new', { exact: true })).toBeVisible();

  await dialog.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(page.getByText('ARC-0002 created.')).toBeVisible();
  const created = record(await daemon.api('GET', '/api/v1/tickets/ARC-0002'), 'the detail');
  expect(record(created['ticket'], 'the ticket')['labels']).toEqual([
    'backend',
    'profile:large',
    'release-blocker',
  ]);
});
