import type { Locator, Page } from '@playwright/test';
import { seedProject } from '../support/seed';
import { expect, test } from '../support/fixtures';

const DISPATCHER = (page: Page) => page.getByRole('form', { name: 'Dispatcher configuration' });

// Each settings page with what shows once its data is in.
const PAGES: readonly (readonly [string, (page: Page) => Locator])[] = [
  ['general', (page) => page.getByText(/NULLRADIX starts|cannot start NULLRADIX/)],
  ['appearance', (page) => page.getByRole('radio', { name: 'NULLRADIX' })],
  ['themes', (page) => page.getByText(/No source yet/)],
  ['snippets', (page) => page.getByRole('list', { name: 'Snippets' }).getByText('Bigger cards')],
  [
    'projects',
    (page) => page.getByRole('list', { name: 'Projects' }).getByText('ARC', { exact: true }),
  ],
  [
    'accounts',
    (page) =>
      page
        .getByRole('listitem', { name: 'Work' })
        .getByText('login not checked while Claude usage is off', {
          exact: true,
        }),
  ],
  ['customizations', (page) => page.getByText('Nothing is customized yet.')],
  ['security', (page) => page.getByText(/Not confirmed|Confirmed until/)],
  ['dispatcher/operation', DISPATCHER],
  ['dispatcher/merging', DISPATCHER],
  ['dispatcher/profiles', (page) => page.getByRole('listitem', { name: 'profile 1' })],
  ['dispatcher/accounts', DISPATCHER],
  ['dispatcher/research', DISPATCHER],
  ['dispatcher/claude', DISPATCHER],
  ['dispatcher/prompts', (page) => page.getByRole('textbox', { name: 'Work template' })],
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
  const controls = [...root.querySelectorAll('button, input, textarea')].filter(shown);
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
  await expect(key).toBeFocused();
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
    for (const [shown, loaded] of PAGES) {
      await page.goto(`/settings#${shown}`);
      await expect(loaded(page)).toBeVisible();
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
