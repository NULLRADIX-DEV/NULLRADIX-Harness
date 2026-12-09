import { expect, test } from '../support/fixtures';
import { record, text } from '../support/json';
import { seedProject } from '../support/seed';

test('a budget is added, changed and deleted on the costs page', async ({ page }) => {
  await page.goto('/costs');
  await expect(page.getByText('No budgets')).toBeVisible();

  await page.getByRole('button', { name: 'Add budget' }).click();
  const form = page.getByRole('dialog', { name: 'Add budget' });
  const dollars = form.getByRole('textbox', { name: 'Dollar limit (USD)' });
  await dollars.fill('0.001');
  await form.getByRole('button', { name: 'Add budget' }).click();
  await expect(dollars).toHaveAttribute('aria-invalid', 'true');
  await dollars.fill('12.50');
  await form.getByRole('button', { name: 'Add budget' }).click();
  await expect(form).toBeHidden();

  const list = page.getByRole('list', { name: 'Budgets' });
  await expect(list.getByText('All runs')).toBeVisible();
  await expect(list.getByText('$0.00 of $12.50')).toBeVisible();
  await expect(list.getByText('OK', { exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Edit the day budget of all runs' }).click();
  const edit = page.getByRole('dialog', { name: 'Edit day budget of all runs' });
  await edit.getByRole('textbox', { name: 'Dollar limit (USD)' }).fill('20');
  await edit.getByRole('button', { name: 'Save' }).click();
  await expect(list.getByText('$0.00 of $20.00')).toBeVisible();

  await page.getByRole('button', { name: 'Delete the day budget of all runs' }).click();
  await page
    .getByRole('alertdialog', { name: 'Delete day budget of all runs' })
    .getByRole('button', { name: 'Delete' })
    .click();
  await expect(page.getByText('No budgets')).toBeVisible();
});

test.describe('a reached budget', () => {
  test.use({ daemonEnv: { FAKE_CLAUDE_MODE: 'usage' } });

  test('holds the dispatcher, shows the banner and is released by a person', async ({
    page,
    daemon,
  }) => {
    const seed = await seedProject(daemon, { repository: true });
    await daemon.cli([
      'ticket',
      'create',
      'Build the login',
      '--board',
      seed.boardId,
      '--label',
      'manual',
      '--acceptance',
      'It works',
      '--planned',
    ]);
    await daemon.cli(['plan', 'write', 'ARC-1', '--plan', 'Do it', '--handbook', 'npm test']);
    // a person starts runs by hand: use the signed-in tab
    const started = record(
      await page.evaluate(async () => {
        const response = await fetch('/api/v1/tickets/ARC-1/work-runs', {
          method: 'POST',
          headers: { 'X-Nullradix-Key': sessionStorage.getItem('nullradix-tab-key') ?? '' },
        });
        return (await response.json()) as unknown;
      }),
      'the start',
    );
    const runId = text(started['run'], 'id');
    await expect
      .poll(async () => text(await daemon.api('GET', `/api/v1/runs/${runId}`), 'status'), {
        timeout: 60_000,
      })
      .toBe('succeeded');
    await daemon.cli(['dispatcher', 'enable']);
    await daemon.api('POST', '/api/v1/budgets', { scope: 'all', period: 'day', limitUsd: 0.4 });

    await page.goto('/dashboard');
    const banner = page.getByRole('status').filter({ hasText: 'New runs are held by a budget' });
    await expect(banner).toBeVisible();
    await expect(banner.getByText(/^Day budget of all runs reached/)).toBeVisible();
    await expect(page.getByRole('button', { name: 'Dispatcher: Budget reached' })).toBeVisible();

    await banner.getByRole('link', { name: 'Open the budgets' }).click();
    await expect(page).toHaveURL(/\/costs$/);
    const list = page.getByRole('list', { name: 'Budgets' });
    await expect(list.getByText('Reached', { exact: true })).toBeVisible();
    await expect(list.getByText('$0.43 of $0.40')).toBeVisible();

    await page.getByRole('button', { name: 'Release the day budget of all runs' }).click();
    const confirm = page.getByRole('dialog', { name: 'Release day budget of all runs' });
    await expect(confirm.getByText('Runs start again until the end of this day.')).toBeVisible();
    await confirm.getByRole('button', { name: 'Release' }).click();
    await expect(list.getByText(/^Released until/)).toBeVisible();
    await expect(page.getByText('New runs are held by a budget')).toBeHidden();
    await expect(page.getByRole('button', { name: /^Dispatcher: Budget reached/ })).toHaveCount(0);
  });
});
