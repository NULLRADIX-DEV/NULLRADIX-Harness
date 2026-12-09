import { expect, test } from '../support/fixtures';
import { text } from '../support/json';

const TITLE = 'Install the Claude plugin';

test.beforeEach(async ({ daemon }) => {
  await daemon.api('PATCH', '/api/v1/settings/interface', { setupDismissed: true });
});

test('the prompt installs the plugin after a confirmation and ends with the reload hint', async ({
  page,
  daemon,
}) => {
  await page.goto('/board');
  const prompt = page.getByRole('dialog', { name: TITLE });
  await expect(prompt).toBeVisible();
  await expect(prompt).toContainText('Not installed');
  await prompt.getByRole('button', { name: 'Install', exact: true }).click();
  await expect(prompt.getByLabel('Confirmation code')).toBeVisible();

  const code = text(await daemon.api('POST', '/api/v1/auth/step-up-codes'), 'code');
  await prompt.getByLabel('Confirmation code').fill(code);
  await prompt.getByRole('button', { name: 'Confirm', exact: true }).click();
  await expect(prompt.getByText('Confirmed - install now.')).toBeVisible();
  await prompt.getByRole('button', { name: 'Install', exact: true }).click();

  // the install runs the Claude commands of every account, which takes a while on a busy machine
  await expect(prompt.getByText('Type /reload-plugins in running Claude sessions.')).toBeVisible({
    timeout: 60_000,
  });
  await prompt.getByRole('button', { name: 'Close' }).click();
  await expect(prompt).toBeHidden();
  await page.reload();
  await expect(page.getByRole('navigation', { name: 'Main navigation' })).toBeVisible();
  await expect(page.getByRole('dialog', { name: TITLE })).toHaveCount(0);
});

test('Not now keeps the prompt away for the tab session', async ({ page }) => {
  await page.goto('/board');
  const prompt = page.getByRole('dialog', { name: TITLE });
  await prompt.getByRole('button', { name: 'Not now' }).click();
  await expect(prompt).toBeHidden();
  await page.reload();
  await expect(page.getByRole('navigation', { name: 'Main navigation' })).toBeVisible();
  await expect(page.getByRole('heading', { level: 1, name: 'Board' })).toBeVisible();
  await expect(prompt).toHaveCount(0);
});

test("Don't ask again keeps it away for good", async ({ page, daemon }) => {
  await page.goto('/board');
  const prompt = page.getByRole('dialog', { name: TITLE });
  await prompt.getByRole('button', { name: "Don't ask again" }).click();
  await expect(prompt).toBeHidden();
  const saved = await daemon.api('GET', '/api/v1/settings/interface');
  expect(saved).toMatchObject({ pluginPromptDismissed: true });
  await page.reload();
  await expect(page.getByRole('heading', { level: 1, name: 'Board' })).toBeVisible();
  await expect(prompt).toHaveCount(0);
});

test('Escape does what Not now does', async ({ page }) => {
  await page.goto('/board');
  const prompt = page.getByRole('dialog', { name: TITLE });
  await expect(prompt).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(prompt).toBeHidden();
});

test('a fresh install sees the guide first and no prompt', async ({ page, daemon }) => {
  await daemon.api('PATCH', '/api/v1/settings/interface', { setupDismissed: false });
  await page.goto('/');
  await expect(page).toHaveURL(/\/setup$/);
  await expect(page.getByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
  await page.goto('/board');
  await expect(page.getByRole('link', { name: /Get started/ })).toBeVisible();
  await expect(page.getByRole('dialog', { name: TITLE })).toHaveCount(0);
});
