import { join } from 'node:path';
import { expect, test } from '../support/fixtures';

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
  await expect(panel.getByRole('button', { name: 'Back up now' })).toBeEnabled();
  await panel.getByRole('button', { name: 'Back up now' }).click();
  await expect(panel.getByText('Up to date')).toBeVisible();
  await expect(panel.getByText('Last commit')).toBeVisible();

  const log = await daemon.git(folder, ['log', '--format=%an|%s']);
  expect(log.trim()).toBe('NULLRADIX|memory backup');
  const files = await daemon.git(folder, ['ls-files']);
  expect(files).toMatch(/^nullradix-memory\/General\/answer-short-[0-9a-f-]+\.md$/m);

  await page.setViewportSize({ width: 390, height: 844 });
  const overflow = await page.evaluate<number>(
    'document.documentElement.scrollWidth - document.documentElement.clientWidth',
  );
  expect(overflow).toBeLessThanOrEqual(0);
});
