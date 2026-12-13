import { join } from 'node:path';
import { expect, test } from '../support/fixtures';
import { text } from '../support/json';

test('memory is backed up into a new git folder from the settings, also on a narrow screen', async ({
  page,
  daemon,
}) => {
  await daemon.api('POST', '/api/v1/memory', {
    kind: 'rule',
    title: 'Answer short',
    body: 'No filler.',
    scope: 'global',
  });
  const folder = join(daemon.work, 'backup');

  await page.goto('/settings#memory-backup');
  const panel = page.getByRole('region', { name: 'Memory backup' });
  await expect(panel.getByText('No backup yet')).toBeVisible();
  await panel.getByRole('textbox', { name: 'Backup folder' }).fill(folder);
  await panel.getByRole('button', { name: 'Save' }).click();
  // a new folder sends memory somewhere else: it needs the confirmation of the person
  await expect(panel.getByText(/need a confirmation/)).toBeVisible();
  const code = text(await daemon.api('POST', '/api/v1/auth/step-up-codes'), 'code');
  await panel.getByRole('textbox', { name: 'Confirmation code' }).fill(code);
  await panel.getByRole('button', { name: 'Confirm', exact: true }).click();
  await expect(panel.getByText(/Confirmed until/)).toBeVisible();
  await panel.getByRole('button', { name: 'Save' }).click();
  await expect(panel.getByRole('button', { name: 'Back up now' })).toBeEnabled();
  await panel.getByRole('button', { name: 'Back up now' }).click();
  await expect(panel.getByText('Up to date')).toBeVisible();
  await expect(panel.getByText('Last commit')).toBeVisible();

  const branch = text(await daemon.api('GET', '/api/v1/memory/backup'), 'branch');
  expect(branch).toMatch(/^nullradix-memory\/[a-z0-9-]+$/);
  const log = await daemon.git(folder, ['log', '--format=%an|%s', branch]);
  expect(log.trim()).toBe('NULLRADIX|memory backup');
  const files = await daemon.git(folder, ['ls-tree', '-r', '--name-only', branch]);
  expect(files).toMatch(/^General\/answer-short-[0-9a-f-]+\.md$/m);
  // the checked-out branch and the working tree are not touched
  expect(await daemon.git(folder, ['status', '--short'])).toBe('');

  await page.setViewportSize({ width: 390, height: 844 });
  const overflow = await page.evaluate<number>(
    'document.documentElement.scrollWidth - document.documentElement.clientWidth',
  );
  expect(overflow).toBeLessThanOrEqual(0);
});
