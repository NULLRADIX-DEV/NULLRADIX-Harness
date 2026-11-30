import type { Page } from '@playwright/test';
import { seedProject } from '../support/seed';
import { expect, test } from '../support/fixtures';

const PAGES = [
  'general',
  'appearance',
  'themes',
  'snippets',
  'projects',
  'accounts',
  'customizations',
  'security',
  'dispatcher/operation',
  'dispatcher/merging',
  'dispatcher/profiles',
  'dispatcher/accounts',
  'dispatcher/research',
  'dispatcher/claude',
  'dispatcher/prompts',
];

// Lists the controls in a scope whose boxes cross; hidden and folded-away ones do not count.
const OVERLAPS = `(selector) => {
  const root = document.querySelector(selector);
  if (!root) return [selector + ' is missing'];
  const shown = (element) => {
    const box = element.getBoundingClientRect();
    const folded = element.closest('details:not([open])');
    return box.width > 1 && box.height > 1 &&
      getComputedStyle(element).visibility !== 'hidden' &&
      element.closest('.visually-hidden') === null &&
      (folded === null || element.closest('summary') !== null);
  };
  const controls = [...root.querySelectorAll('button, input, select, textarea')].filter(shown);
  const name = (element) =>
    element.tagName.toLowerCase() + ' "' + (element.getAttribute('aria-label') ?? element.textContent).trim() + '"';
  const found = [];
  controls.forEach((one, at) => {
    for (const other of controls.slice(at + 1)) {
      if (one.contains(other) || other.contains(one)) continue;
      const a = one.getBoundingClientRect();
      const b = other.getBoundingClientRect();
      const width = Math.min(a.right, b.right) - Math.max(a.left, b.left);
      const height = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
      if (width > 1 && height > 1) found.push(name(one) + ' crosses ' + name(other));
    }
  });
  return found;
}`;

function overlaps(page: Page, scope: string): Promise<string[]> {
  return page.evaluate<string[]>(`(${OVERLAPS})(${JSON.stringify(scope)})`);
}

test('a settings form opens in a dialog that keeps the focus and gives it back', async ({
  page,
}) => {
  await page.goto('/settings#projects');
  const opener = page.getByRole('button', { name: 'New project' });
  await opener.click();
  const dialog = page.getByRole('dialog', { name: 'New project' });
  const key = dialog.getByRole('textbox', { name: 'Key' });
  await expect(key).toBeFocused();

  await page.keyboard.press('Shift+Tab');
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(key).toBeFocused();

  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(opener).toBeFocused();

  await opener.click();
  await key.fill('NX');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('alertdialog', { name: 'Discard input' })).toBeVisible();
  await page.getByRole('button', { name: 'Keep editing' }).click();
  await expect(key).toHaveValue('NX');
  await dialog.getByRole('textbox', { name: 'Name' }).fill('Nexus');
  await dialog.getByRole('button', { name: 'Create project' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('list', { name: 'Projects' }).getByText('Nexus')).toBeVisible();
  await expect(opener).toBeFocused();
});

for (const width of [1280, 900]) {
  test(`no control of a settings page or its dialogs crosses another at ${String(width)} px`, async ({
    page,
    daemon,
  }) => {
    await seedProject(daemon);
    await daemon.api('POST', '/api/v1/snippets', {
      id: 'bigger-cards',
      name: 'Bigger cards',
      css: '.card { padding: 2px; }',
    });
    await daemon.api('POST', '/api/v1/accounts', { name: 'Work' });
    await page.setViewportSize({ width, height: 800 });
    let opened = 0;
    for (const shown of PAGES) {
      await page.goto(`/settings#${shown}`);
      await expect(page.getByRole('heading', { level: 2 })).toBeVisible();
      await page.waitForLoadState('networkidle');
      expect(await overlaps(page, 'main'), shown).toEqual([]);
      const openers = page.locator('main button[aria-haspopup="dialog"]:visible');
      for (let at = 0; at < (await openers.count()); at += 1) {
        const opener = openers.nth(at);
        const label = (await opener.getAttribute('aria-label')) ?? (await opener.innerText());
        await opener.click();
        opened += 1;
        const dialog = page.locator('[aria-modal="true"]');
        await expect(dialog).toBeVisible();
        expect(await overlaps(page, '[aria-modal="true"]'), `${shown}: ${label}`).toEqual([]);
        await page.keyboard.press('Escape');
        await expect(dialog).toBeHidden();
      }
    }
    // projects, snippets, accounts, customizations, the catalog and every profile and rule
    expect(opened).toBeGreaterThan(20);
  });
}
