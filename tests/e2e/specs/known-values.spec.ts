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
  await expect(labels).toHaveAccessibleDescription('New: release-blocker');
  await expect(dialog.getByText('New: release-blocker')).toBeVisible();

  await dialog.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(page.getByText('ARC-0002 created.')).toBeVisible();
  const created = record(await daemon.api('GET', '/api/v1/tickets/ARC-0002'), 'the detail');
  expect(record(created['ticket'], 'the ticket')['labels']).toEqual([
    'backend',
    'profile:large',
    'release-blocker',
  ]);
});

test('the active option of a long list scrolls into view', async ({ page, daemon }) => {
  await seedProject(daemon);
  await page.goto('/board');
  await page.getByRole('button', { name: 'New ticket' }).click();
  const dialog = page.getByRole('dialog', { name: /New ticket/ });
  const labels = dialog.getByRole('combobox', { name: 'Labels' });
  const list = dialog.getByRole('listbox', { name: 'Labels' });
  await labels.focus();
  await labels.press('ArrowDown');
  const options = list.getByRole('option');
  await expect(options.first()).toHaveAttribute('aria-selected', 'true');
  await expect(options.first()).toBeInViewport();
  // the dispatcher keywords alone are more than the list shows at once
  await expect(options.last()).not.toBeInViewport();

  await labels.press('ArrowUp');
  await expect(options.last()).toHaveAttribute('aria-selected', 'true');
  await expect(options.last()).toBeInViewport();
  await expect(options.first()).not.toBeInViewport();

  await labels.press('ArrowDown');
  await expect(options.first()).toHaveAttribute('aria-selected', 'true');
  await expect(options.first()).toBeInViewport();
});
