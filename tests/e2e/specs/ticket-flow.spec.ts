import { writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { list, record } from '../support/json';
import { seedProject } from '../support/seed';

const TITLE = 'Build the discount';
const ACCEPTANCE = 'The price drops by the discount';

async function dispatcherMenu(page: Page, item: string): Promise<void> {
  await page.getByRole('button', { name: /^Dispatcher:/ }).click();
  await page.getByRole('menuitem', { name: item }).click();
}

test('a ticket is created, dispatched, reviewed and merged', async ({ page, daemon }) => {
  const seed = await seedProject(daemon, { repository: true });
  // no estimate to wait for: the ticket starts at once
  const estimator = join(daemon.work, 'no-estimates.json');
  await writeFile(estimator, JSON.stringify({ estimator: { enabled: false } }));
  await daemon.cli(['dispatcher', 'config', 'set', '--file', estimator]);
  await page.goto('/board');

  await page.getByRole('button', { name: 'New ticket' }).click();
  const dialog = page.getByRole('dialog', { name: /New ticket/ });
  await dialog.getByLabel('Title').fill(TITLE);
  await dialog.getByRole('combobox', { name: 'Labels' }).fill('auto');
  await dialog.getByLabel('Acceptance').fill(ACCEPTANCE);
  await dialog.getByLabel('Needs planning').uncheck();
  await dialog.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(page.getByText('ARC-0001 created.')).toBeVisible();

  // the plan comes from the CLI, as a planning run would write it
  await daemon.cli(['plan', 'write', 'ARC-0001', '--plan', 'Apply it', '--handbook', 'npm test']);
  const card = (column: string) =>
    page.getByRole('region', { name: column }).getByRole('button', { name: new RegExp(TITLE) });
  await expect(card('Planned')).toBeVisible();

  await dispatcherMenu(page, 'Enable');
  // the pass must not reach the server before the switch does
  await expect(page.getByRole('button', { name: /^Dispatcher:/ })).not.toHaveText(
    'Dispatcher: Off',
  );
  await dispatcherMenu(page, 'Run pass now');
  await expect(card('In progress')).toBeVisible();
  await expect
    .poll(async () => {
      const runs = list(
        await daemon.api('GET', '/api/v1/runs?ticketKey=ARC-0001&kind=work'),
        'items',
      );
      // the ticket moves before its run exists
      return runs.length === 0 ? undefined : record(runs[0], 'a run')['status'];
    })
    .toBe('succeeded');

  // the fake Claude does not call the CLI; the test plays the agent finishing its ticket
  await daemon.cli([
    'ticket',
    'move',
    'ARC-0001',
    'done',
    '--acceptance',
    ACCEPTANCE,
    '--author',
    'worker-ARC-0001',
  ]);
  await dispatcherMenu(page, 'Run pass now');
  await expect(card('Blocked')).toBeVisible();

  await card('Blocked').click();
  const ticket = page.getByRole('dialog', { name: 'Ticket ARC-0001' });
  await ticket.getByRole('tab', { name: 'Review' }).click();
  await expect(
    ticket.getByText('The ticket waits for a review before it is merged.'),
  ).toBeVisible();
  await expect(ticket.getByText('price.ts', { exact: true })).toBeVisible();
  await ticket.getByRole('button', { name: 'Accept', exact: true }).click();

  // done starts folded away with its count; the panel covers it, so close it and open done
  const done = page.getByRole('region', { name: 'Done' });
  await expect(done.getByRole('button', { name: 'Show 1' })).toBeVisible();
  await ticket.getByRole('button', { name: 'Close' }).click();
  await done.getByRole('button', { name: 'Show 1' }).click();
  await expect(card('Done')).toBeVisible();
  // the accept queues the merge; a pass carries it out
  await dispatcherMenu(page, 'Run pass now');
  await card('Done').click();
  await ticket.getByRole('tab', { name: 'Activity' }).click();
  await ticket.getByRole('tab', { name: 'Merges' }).click();
  // every tab panel stays mounted, so the History timeline holds a "Merged" entry too
  await expect(
    ticket.getByRole('tabpanel', { name: 'Merges' }).getByText('Merged', { exact: true }),
  ).toBeVisible();
  const merged = await daemon.git(seed.repository, ['show', 'main:src/price.ts']);
  expect(merged).toContain('0.9');
});
