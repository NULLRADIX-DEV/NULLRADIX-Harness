import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

test('a card is renamed and re-prioritised in place and the board goes compact and back', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, {
    title: 'Edit in place',
    priority: 'high',
    needsPlanning: false,
  });
  await page.goto('/board');
  const backlog = page.getByRole('region', { name: 'Backlog' });
  const card = backlog.locator('[data-key="ARC-0001"]');
  await expect(card.getByRole('button', { name: /Edit in place/ })).toBeVisible();

  await card.getByRole('button', { name: /Edit in place/ }).focus();
  await page.keyboard.press('e');
  const input = card.getByRole('textbox', { name: 'Title of ARC-0001' });
  await input.fill('Renamed in place');
  await input.press('Enter');
  await expect(card.getByRole('button', { name: /Renamed in place/ })).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  await card.getByRole('button', { name: 'Priority High, change' }).click();
  await page.getByRole('menuitemradio', { name: 'Urgent' }).click();
  await expect(page.getByText('ARC-0001 priority set to Urgent').first()).toBeVisible();
  await expect(card.getByRole('button', { name: 'Priority Urgent, change' })).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  await page.reload();
  await expect(backlog.getByRole('button', { name: /Renamed in place/ })).toBeVisible();
  const density = page.getByRole('radiogroup', { name: 'Card density' });
  // the density is kept on the daemon, so the reload waits for the save to be answered
  const saved = () =>
    page.waitForResponse(
      (response) =>
        response.url().endsWith('/api/v1/settings/interface') &&
        response.request().method() === 'PATCH',
    );
  const compactSaved = saved();
  await density.getByRole('radio', { name: 'Compact' }).click();
  await expect(page.locator('.db-columns')).toHaveAttribute('data-density', 'compact');
  expect((await compactSaved).status()).toBe(200);
  await page.reload();
  await expect(page.locator('.db-columns')).toHaveAttribute('data-density', 'compact');
  const comfortableSaved = saved();
  await density.getByRole('radio', { name: 'Comfortable' }).click();
  await expect(page.locator('.db-columns')).toHaveAttribute('data-density', 'comfortable');
  expect((await comfortableSaved).status()).toBe(200);
});

test('a label is added from the card and is still a chip after a reload', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon);
  const tickets = `/api/v1/projects/${seed.projectId}/boards/${seed.boardId}/tickets`;
  await daemon.api('POST', tickets, { title: 'Label in place', needsPlanning: false });
  await page.goto('/board');
  const card = page.getByRole('region', { name: 'Backlog' }).locator('[data-key="ARC-0001"]');
  await card.hover();
  await card.getByRole('button', { name: 'Add a label' }).click();
  await page.getByRole('textbox', { name: 'Filter or add a label' }).fill('fresh');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  await expect(page.getByText('ARC-0001 labels updated').first()).toBeVisible();
  await expect(card.getByText('fresh')).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  await page.reload();
  await expect(
    page
      .getByRole('region', { name: 'Backlog' })
      .locator('[data-key="ARC-0001"]')
      .getByText('fresh'),
  ).toBeVisible();
});
