import { text } from '../support/json';
import { expect, test } from '../support/fixtures';
import { chooseOption } from '../support/select';

const SECTIONS = [
  ['general', 'General'],
  ['appearance', 'Appearance'],
  ['interface', 'Interface'],
  ['themes', 'Themes'],
  ['snippets', 'CSS snippets'],
  ['projects', 'Projects'],
  ['accounts', 'Accounts'],
  ['usage', 'Usage'],
  ['customizations', 'Customizations'],
  ['dispatcher', 'Dispatcher'],
  ['security', 'Security'],
] as const;

const PAGES = [
  ['operation', 'Operation', 'Autopilot'],
  ['merging', 'Merge and worktrees', 'Worktree setup'],
  ['profiles', 'Profiles and rules', 'Escalation ladder'],
  ['accounts', 'Account choice', 'Accounts'],
  ['research', 'Research and planning', 'Planning'],
  ['claude', 'Claude call', 'Confirmation'],
  ['prompts', 'Prompts', 'Prompts'],
] as const;

test('every section opens from its address and from the navigation', async ({ page }) => {
  for (const [id, title] of SECTIONS) {
    await page.goto(`/settings#${id}`);
    await expect(
      page.getByRole('heading', { level: 2, name: new RegExp(`^${title}`) }),
    ).toBeVisible();
  }
  await page.goto('/settings');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  for (const [id, title] of SECTIONS) {
    await nav.getByRole('link', { name: title, exact: true }).click();
    await expect(page).toHaveURL(new RegExp(`/settings#${id}(/.*)?$`));
    await expect(
      page.getByRole('heading', { level: 2, name: new RegExp(`^${title}`) }),
    ).toBeFocused();
  }
});

test('each sub-page of the dispatcher shows its groups and hides the others', async ({ page }) => {
  for (const [id, label, group] of PAGES) {
    await page.goto(`/settings#dispatcher/${id}`);
    await expect(page.getByRole('heading', { level: 2 })).toHaveText(`Dispatcher / ${label}`);
    await expect(page.getByRole('heading', { level: 4, name: group, exact: true })).toBeVisible();
    await expect(
      page
        .getByRole('navigation', { name: 'Settings sections' })
        .getByRole('link', { name: label }),
    ).toHaveAttribute('aria-current', 'page');
  }
  await page.goto('/settings#dispatcher/operation');
  await expect(page.getByRole('heading', { level: 4, name: 'Profiles', exact: true })).toBeHidden();
});

test('a deep link survives a reload and the back button returns to the last section', async ({
  page,
}) => {
  await page.goto('/settings#dispatcher/profiles');
  await expect(page.getByRole('form', { name: 'Dispatcher configuration' })).toBeVisible();
  await page.reload();
  await expect(page.getByRole('heading', { level: 2 })).toHaveText(
    'Dispatcher / Profiles and rules',
  );

  await page.goto('/settings#projects');
  await expect(page.getByRole('heading', { level: 2, name: 'Projects' })).toBeVisible();
  await page.goBack();
  await expect(page.getByRole('heading', { level: 2 })).toHaveText(
    'Dispatcher / Profiles and rules',
  );
});

test('the filter narrows the navigation and Enter opens the first match', async ({ page }) => {
  await page.goto('/settings');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await nav.getByRole('searchbox', { name: 'Filter settings' }).fill('catalog');
  await expect(nav.getByRole('link')).toHaveText(['Themes']);
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/#themes$/);
  await expect(page.getByRole('heading', { name: 'Theme catalog' })).toBeVisible();
});

test('a field of the dispatcher finds the dispatcher', async ({ page }) => {
  await page.goto('/settings');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await nav.getByRole('searchbox', { name: 'Filter settings' }).fill('escalation');
  await expect(nav.getByRole('link')).toHaveText(['Dispatcher']);
});

test('the arrow keys walk the navigation', async ({ page }) => {
  await page.goto('/settings');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await nav.getByRole('link', { name: 'General' }).focus();
  await page.keyboard.press('ArrowDown');
  await expect(nav.getByRole('link', { name: 'Appearance' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('radiogroup', { name: 'Theme' })).toBeVisible();
});

test('a confirmation link keeps the dispatcher and its edits', async ({ page, daemon }) => {
  await page.goto('/settings#dispatcher/operation');
  const form = page.getByRole('form', { name: 'Dispatcher configuration' });
  const wip = form.getByRole('textbox', { name: 'Parallel tickets (WIP)' });
  await wip.fill('9');

  const code = text(await daemon.api('POST', '/api/v1/auth/step-up-codes'), 'code');
  await page.evaluate(`window.location.hash = 'confirm=${code}'`);

  await expect(page.getByText(/Confirmed for 10 minutes/)).toBeVisible();
  await expect(page.getByRole('heading', { level: 2 })).toHaveText('Dispatcher / Operation');
  await expect(wip).toHaveValue('9');
});

test('edits that are not saved are asked about before another section opens', async ({ page }) => {
  await page.goto('/settings#dispatcher/operation');
  const form = page.getByRole('form', { name: 'Dispatcher configuration' });
  await form.getByRole('textbox', { name: 'Parallel tickets (WIP)' }).fill('9');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  const question = page.getByRole('alertdialog', { name: 'Leave without saving?' });

  await nav.getByRole('link', { name: 'Projects' }).click();
  await expect(question).toBeVisible();
  await question.getByRole('button', { name: 'Stay' }).click();
  await expect(question).toBeHidden();
  await expect(page).toHaveURL(/#dispatcher\/operation$/);

  await nav.getByRole('link', { name: 'Projects' }).click();
  await question.getByRole('button', { name: 'Leave' }).click();
  await expect(page).toHaveURL(/#projects$/);
});

test('a save with a wrong field on another page opens that page at the field', async ({ page }) => {
  await page.goto('/settings#dispatcher/accounts');
  const form = page.getByRole('form', { name: 'Dispatcher configuration' });
  const field = form.getByRole('textbox', { name: 'Account full from (percent)' });
  await field.fill('10');
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await nav.getByRole('link', { name: 'Operation' }).click();
  await form.getByRole('button', { name: 'Save dispatcher settings' }).click();

  await expect(page.getByRole('heading', { level: 2 })).toHaveText('Dispatcher / Account choice');
  await expect(field).toBeFocused();
  await expect(nav.getByRole('link', { name: /Account choice\s*, has errors/ })).toBeVisible();
});

test('the theme cards apply a theme and the theme still styles the settings', async ({ page }) => {
  await page.goto('/settings#appearance');
  const cards = page.getByRole('radiogroup', { name: 'Theme' });
  await expect(cards.getByRole('radio', { name: 'NULLRADIX' })).toBeChecked();
  await expect(page.locator('html')).toHaveAttribute('data-theme-mode', 'nullradix');
  await cards.getByRole('radio', { name: 'Light', exact: true }).check();
  await expect(page.locator('html')).toHaveAttribute('data-theme-mode', 'light');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await expect(page.locator('.theme-card.active')).toContainText('Light');
});

test('a wide window keeps each setting close to its label', async ({ page }) => {
  await page.setViewportSize({ width: 2560, height: 1200 });
  await page.goto('/settings#dispatcher/operation');
  const rows = page.locator('.setting-row');
  await expect(rows.first()).toBeVisible();
  const widths: number[] = [];
  for (const row of await rows.all()) {
    const box = await row.boundingBox();
    if (box !== null) widths.push(box.width);
  }
  expect(widths.length).toBeGreaterThan(0);
  for (const width of widths) expect(width).toBeLessThanOrEqual(1040);
});

test('a single account shows its details beside its head in a wide section', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/settings#accounts');
  const row = page.locator('.account-row');
  await expect(row).toHaveCount(1);
  await expect(row).toBeVisible();
  const head = await row.locator('.account-main').boundingBox();
  const details = await row.locator('.account-details').boundingBox();
  if (head === null || details === null)
    throw new Error('the account tile lost its head or details');
  expect(details.x).toBeGreaterThanOrEqual(head.x + head.width - 1);
  expect(Math.abs(details.y - head.y)).toBeLessThan(2);
});

test('a narrow window keeps one column with the navigation on top', async ({ page }) => {
  await page.goto('/settings#appearance');
  await page.setViewportSize({ width: 390, height: 844 });
  const nav = page.getByRole('navigation', { name: 'Settings sections' });
  await expect(nav).toBeVisible();
  const navBox = await nav.boundingBox();
  const content = await page.getByRole('heading', { level: 2, name: 'Appearance' }).boundingBox();
  expect(navBox).not.toBeNull();
  expect(content).not.toBeNull();
  expect(content?.y ?? 0).toBeGreaterThan((navBox?.y ?? 0) + (navBox?.height ?? 0) - 1);
  const overflow = await page.evaluate<number>(
    'document.documentElement.scrollWidth - document.documentElement.clientWidth',
  );
  expect(overflow).toBeLessThanOrEqual(0);
});

test('a narrow window shows the shown sub-page in the strip and keeps the save bar in flow', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/settings#dispatcher/profiles');
  const link = page
    .getByRole('navigation', { name: 'Settings sections' })
    .getByRole('link', { name: 'Profiles and rules' });
  await expect(link).toBeInViewport({ ratio: 1 });

  const form = page.getByRole('form', { name: 'Dispatcher configuration' });
  await chooseOption(form.getByLabel('Default profile'), 'small');
  const bar = page.locator('.settings-footer');
  await expect(bar).toBeVisible();
  expect(
    await page.evaluate<string>(
      "getComputedStyle(document.querySelector('.settings-footer')).position",
    ),
  ).toBe('static');
});
