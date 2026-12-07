import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

const ACCEPTANCE = 'It works';

test('the done column groups by time or spec, and the choice is saved at once', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  for (const [title, spec] of [
    ['Login form', '001-login'],
    ['Login errors', '001-login'],
    ['Loose end', null],
  ] as const) {
    await daemon.api('POST', tickets, { title, spec, needsPlanning: false });
  }
  for (const key of ['ARC-0001', 'ARC-0002', 'ARC-0003']) {
    await daemon.api('POST', `/api/v1/tickets/${key}/move`, {
      status: 'done',
      acceptance: ACCEPTANCE,
    });
  }
  await page.goto('/board');

  const done = page.getByRole('region', { name: 'Done' });
  await done.getByRole('button', { name: 'Show 3' }).click();
  await expect(done.getByRole('button', { name: 'Today (3)' })).toHaveAttribute(
    'aria-expanded',
    'true',
  );

  await done.getByRole('button', { name: 'Done column options' }).click();
  await page.getByRole('menuitemradio', { name: 'Spec' }).click();
  await expect(done.getByRole('button', { name: '001-login (2)' })).toBeVisible();
  await expect(done.getByRole('button', { name: 'No spec (1)' })).toBeVisible();

  await done.getByRole('button', { name: '001-login (2)' }).click();
  await expect(done.getByRole('button', { name: /Login form/ })).toHaveCount(0);
  await done.getByRole('button', { name: '001-login (2)' }).click();
  await expect(done.getByRole('button', { name: /Login form/ })).toBeVisible();

  await page.reload();
  await expect(done.getByRole('button', { name: '001-login (2)' })).toBeVisible();
  await expect(done.getByRole('button', { name: 'Today (3)' })).toHaveCount(0);
});

test('hidden columns and compact cards follow the saved interface settings', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, {
    title: 'Labelled card',
    labels: ['auth'],
    steps: ['One step'],
    needsPlanning: false,
  });
  await daemon.api('PATCH', '/api/v1/settings/interface', {
    hideNotNeeded: true,
    hideInPlanning: true,
    density: 'compact',
  });
  await page.goto('/board');

  const backlog = page.getByRole('region', { name: 'Backlog' });
  await expect(backlog.getByRole('button', { name: 'Labels (1)' })).toBeVisible();
  await expect(backlog.getByRole('progressbar')).toHaveCount(0);
  await expect(backlog.getByText('auth', { exact: true })).toHaveCount(0);
  await backlog.getByRole('button', { name: 'Labels (1)' }).click();
  await expect(backlog.getByText('auth', { exact: true })).toBeVisible();

  await expect(page.getByRole('region', { name: 'Not needed' })).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'In planning' })).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'Planned' })).toBeVisible();

  await daemon.api('PATCH', '/api/v1/settings/interface', { hideNotNeeded: false });
  await expect(page.getByRole('region', { name: 'Not needed' })).toBeVisible();
});
