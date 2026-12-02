import type { Page } from '@playwright/test';
import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

function palette(page: Page) {
  return page.getByRole('dialog', { name: 'Search and commands' });
}

async function openPalette(page: Page) {
  await page.keyboard.press('Control+K');
  await expect(palette(page)).toBeVisible();
  return palette(page).getByRole('combobox');
}

test('Ctrl+K finds a ticket by its label and opens it, Escape gives the focus back', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  await daemon.cli([
    'ticket',
    'create',
    'Style the login',
    '--board',
    seed.boardId,
    '--label',
    'frontend',
  ]);
  await daemon.cli(['ticket', 'create', 'Build the prices', '--board', seed.boardId]);
  await page.goto('/inbox');

  const inbox = page.getByRole('link', { name: 'Inbox' });
  await inbox.focus();
  let field = await openPalette(page);
  await expect(field).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(palette(page)).toBeHidden();
  await expect(inbox).toBeFocused();

  field = await openPalette(page);
  await field.fill('frontend');
  const hits = palette(page).getByRole('listbox', { name: 'Results' });
  const option = hits.getByRole('option', { name: /ARC-0001/ });
  await expect(option).toBeVisible();
  await expect(field).toHaveAttribute(
    'aria-activedescendant',
    (await option.getAttribute('id')) ?? '',
  );
  await page.keyboard.press('Enter');
  await expect(palette(page)).toBeHidden();
  await expect(page.getByRole('textbox', { name: 'Title' })).toHaveValue('Style the login');
});

test('the palette enables and pauses the dispatcher and opens a settings page', async ({
  page,
}) => {
  await page.goto('/board');
  const state = page.getByRole('button', { name: /^Dispatcher:/ });
  await expect(state).toHaveText('Dispatcher: Off');

  let field = await openPalette(page);
  await field.fill('enable dispatcher');
  await page.keyboard.press('Enter');
  await expect(palette(page)).toBeHidden();
  await expect(state).not.toHaveText('Dispatcher: Off');

  field = await openPalette(page);
  await field.fill('pause dispatcher');
  await page.keyboard.press('Enter');
  await expect(palette(page)).toBeHidden();
  await expect(page.getByRole('button', { name: 'Dispatcher: Paused' })).toBeVisible();

  field = await openPalette(page);
  await field.fill('resume');
  await page.keyboard.press('Enter');
  await expect(palette(page)).toBeHidden();
  await expect(page.getByRole('button', { name: 'Dispatcher: Paused' })).toBeHidden();

  await page.getByRole('button', { name: /^Search/ }).click();
  await palette(page).getByRole('combobox').fill('dispatcher prompts');
  await palette(page)
    .getByRole('option', { name: /Dispatcher: Prompts/ })
    .click();
  await expect(page).toHaveURL(/\/settings#dispatcher\/prompts$/);
});

test('the palette asks before it leaves unsaved settings', async ({ page }) => {
  await page.goto('/settings#dispatcher/operation');
  const form = page.getByRole('form', { name: 'Dispatcher configuration' });
  await form.getByRole('textbox', { name: 'Parallel tickets (WIP)' }).fill('9');

  const field = await openPalette(page);
  await field.fill('inbox');
  await page.keyboard.press('Enter');
  const question = page.getByRole('alertdialog', { name: 'Leave without saving?' });
  await expect(question).toBeVisible();
  await question.getByRole('button', { name: 'Stay' }).click();
  await expect(page).toHaveURL(/#dispatcher\/operation$/);
});

test('the palette finds a ticket by a fuzzy query and changes its priority', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  await daemon.cli(['ticket', 'create', 'Style the login', '--board', seed.boardId]);
  await page.goto('/inbox');
  await expect(page.getByRole('heading', { name: 'Inbox', level: 1 })).toBeVisible();

  let field = await openPalette(page);
  await field.fill('stl');
  const option = palette(page).getByRole('option', { name: /ARC-0001/ });
  await expect(option).toBeVisible();
  await option.click();
  await expect(palette(page)).toBeHidden();
  await expect(page.getByRole('textbox', { name: 'Title' })).toHaveValue('Style the login');

  field = await openPalette(page);
  await expect(
    palette(page).getByRole('group', { name: 'This ticket' }).getByRole('option').first(),
  ).toBeVisible();
  await field.fill('priority urgent');
  await page.keyboard.press('Enter');
  await expect(palette(page)).toBeHidden();
  await expect(page.getByText('ARC-0001 priority set to Urgent')).toBeVisible();
});
