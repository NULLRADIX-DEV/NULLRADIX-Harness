import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';
import { chooseOption } from '../support/select';

test('the dispatcher overview shows planned steps, the log and suggestions', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  for (const [title, extra] of [
    ['Build the login', []],
    ['Style the login', ['--depends-on', 'ARC-1']],
  ] as const) {
    await daemon.cli([
      'ticket',
      'create',
      title,
      '--board',
      seed.boardId,
      '--label',
      'auto',
      '--acceptance',
      'It works',
      '--planned',
      ...extra,
    ]);
  }
  for (const key of ['ARC-1', 'ARC-2']) {
    await daemon.cli(['plan', 'write', key, '--plan', 'Do it', '--handbook', 'npm test']);
  }
  await page.goto('/board');

  await page.getByRole('button', { name: /^Dispatcher:/ }).click();
  await page.getByRole('menuitem', { name: 'Overview' }).click();
  const overview = page.getByRole('dialog', { name: 'Dispatcher', exact: true });
  await expect(overview).toBeVisible();
  await expect(overview.getByText('No workers running.')).toBeVisible();

  const planned = overview.getByRole('complementary', { name: 'Planned' });
  await expect(planned.getByText('2 tickets in 2 steps')).toBeVisible();
  await expect(planned.getByText('the board has no repository')).toBeVisible();
  const second = planned.getByRole('button', { name: /Step 02/ });
  await second.click();
  await expect(planned.getByText('waits for ARC-0001')).toBeVisible();

  await overview.getByRole('button', { name: 'Enable' }).click();
  await expect(overview.getByRole('button', { name: 'Disable' })).toBeVisible();

  await expect(overview.getByText(/Too few runs: small \(0\/5\)/)).toBeVisible();

  await overview.getByRole('button', { name: 'Show the log' }).click();
  const log = page.getByRole('dialog', { name: 'Dispatcher log' });
  await expect(log.getByLabel('Level')).toBeVisible();
  await chooseOption(log.getByLabel('Level'), 'error and above');
  await expect(log.getByText('No lines.')).toBeVisible();
  await log.getByRole('button', { name: 'Close' }).click();
  await expect(log).toBeHidden();

  await overview.getByRole('button', { name: 'Close' }).click();
  await expect(overview).toBeHidden();
});
