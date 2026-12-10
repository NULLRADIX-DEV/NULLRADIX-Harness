import { existsSync } from 'node:fs';
import { delimiter, join } from 'node:path';
import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { text } from '../support/json';

const TITLE = 'Install the Claude plugin';

// The install runs the claude on the path, never the fake: the daemon gets a path without one.
function pathWithoutClaude(): NodeJS.ProcessEnv {
  const key = Object.keys(process.env).find((name) => name.toUpperCase() === 'PATH') ?? 'PATH';
  const names = ['claude', 'claude.exe', 'claude.cmd', 'claude.bat', 'claude.com'];
  const kept = (process.env[key] ?? '')
    .split(delimiter)
    .filter((dir) => dir !== '' && !names.some((name) => existsSync(join(dir, name))));
  return { [key]: kept.join(delimiter) };
}

const PLUGIN = '/api/v1/plugin';

// The answer of the plugin read, which the prompt decides on.
function pluginAnswer(page: Page) {
  return page.waitForResponse((response) => new URL(response.url()).pathname === PLUGIN);
}

// The plugin reads a page makes after a reload; the prompt decided before asking for none.
function watchPluginReads(page: Page): string[] {
  const reads: string[] = [];
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === PLUGIN) reads.push(request.method());
  });
  return reads;
}

test.use({ daemonEnv: pathWithoutClaude() });

test.beforeEach(async ({ daemon }) => {
  await daemon.api('PATCH', '/api/v1/settings/interface', { setupDismissed: true });
});

test('the install asks for a confirmation and says when Claude Code is missing', async ({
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

  await expect(
    prompt.getByText('Claude Code was not found. Install it, then try again.'),
  ).toBeVisible();
  await expect(prompt.getByRole('button', { name: 'Install', exact: true })).toBeDisabled();
  await expect(prompt.getByRole('button', { name: 'Not now' })).toBeEnabled();
});

test('Not now keeps the prompt away for the tab session', async ({ page }) => {
  await page.goto('/board');
  const prompt = page.getByRole('dialog', { name: TITLE });
  await prompt.getByRole('button', { name: 'Not now' }).click();
  await expect(prompt).toBeHidden();
  const reads = watchPluginReads(page);
  await page.reload();
  await expect(page.getByRole('heading', { level: 1, name: 'Board' })).toBeVisible();
  await page.waitForLoadState('networkidle');
  expect(reads).toEqual([]);
  await expect(prompt).toHaveCount(0);
});

test("Don't ask again keeps it away for good", async ({ page, daemon }) => {
  await page.goto('/board');
  const prompt = page.getByRole('dialog', { name: TITLE });
  await prompt.getByRole('button', { name: "Don't ask again" }).click();
  await expect(prompt).toBeHidden();
  const saved = await daemon.api('GET', '/api/v1/settings/interface');
  expect(saved).toMatchObject({ pluginPromptDismissed: true });
  const reads = watchPluginReads(page);
  await page.reload();
  await expect(page.getByRole('heading', { level: 1, name: 'Board' })).toBeVisible();
  await page.waitForLoadState('networkidle');
  expect(reads).toEqual([]);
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
  const answered = pluginAnswer(page);
  await page.goto('/board');
  await answered;
  await expect(page.getByRole('link', { name: /Get started/ })).toBeVisible();
  await page.waitForLoadState('networkidle');
  await expect(page.getByRole('dialog', { name: TITLE })).toHaveCount(0);
});
