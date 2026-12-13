import { expect, test } from '../support/fixtures';

test('a person runs the consolidation and sees the findings, also on a narrow screen', async ({
  page,
  daemon,
}) => {
  await daemon.api('POST', '/api/v1/memory', {
    kind: 'knowledge',
    title: 'Ports',
    body: 'The daemon picks a free loopback port. It never fixes one.',
    scope: 'global',
  });

  await page.goto('/memory');
  await page.getByRole('radio', { name: 'Upkeep' }).click();
  await expect(page.getByText('No stale entry.')).toBeVisible();

  await page.getByRole('button', { name: 'Run now' }).click();
  const counts = page.getByLabel('Last findings');
  await expect(counts).toBeVisible();
  await expect(counts.getByText('Descriptions filled')).toBeVisible();
  await expect(page.getByText(/started by you/)).toBeVisible();

  await page.getByRole('switch', { name: 'Run daily' }).click();
  await expect(page.getByRole('switch', { name: 'Run daily' })).not.toBeChecked();

  await page.setViewportSize({ width: 390, height: 844 });
  const overflow = await page.evaluate<number>(
    'document.documentElement.scrollWidth - document.documentElement.clientWidth',
  );
  expect(overflow).toBeLessThanOrEqual(0);

  await page.getByRole('radio', { name: 'Entries' }).click();
  await page.getByRole('button', { name: /Ports/ }).click();
  await expect(page.getByText('No review date')).toBeVisible();
  await page.getByRole('button', { name: 'Review in 90 days' }).click();
  await expect(page.getByText(/^on /)).toBeVisible();
});
