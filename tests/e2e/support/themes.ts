import type { Page } from '@playwright/test';
import { expect } from './fixtures';

// Only the person can allow code; the package goes in through the app and its confirm dialog.
export async function installAsPerson(page: Page, pack: string, title: string): Promise<void> {
  await page.goto('/settings#themes');
  await page.getByRole('button', { name: 'Install a theme package' }).click();
  const install = page.getByRole('dialog', { name: 'Install a theme package' });
  await install.getByLabel('Package file').setInputFiles(pack);
  await install.getByRole('button', { name: 'Install', exact: true }).click();
  const dialog = page.getByRole('alertdialog', { name: title });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText('This package contains code');
  await dialog.getByRole('button', { name: /^(Install|Update)$/ }).click();
  await expect(dialog).toBeHidden();
  // the dialog closes when the request starts: the package is in once the list shows its version
  const version = /(\d+\.\d+\.\d+)\?$/.exec(title)?.[1];
  if (version === undefined) throw new Error(`no version in the title ${title}`);
  await expect(page.getByRole('list', { name: 'Installed themes' })).toContainText(`v${version}`);
  await expect(install).toBeHidden();
}
