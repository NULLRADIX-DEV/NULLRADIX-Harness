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
  await density.getByRole('radio', { name: 'Compact' }).click();
  await expect(page.locator('.db-columns')).toHaveAttribute('data-density', 'compact');
  await page.reload();
  await expect(page.locator('.db-columns')).toHaveAttribute('data-density', 'compact');
  await density.getByRole('radio', { name: 'Comfortable' }).click();
  await expect(page.locator('.db-columns')).toHaveAttribute('data-density', 'comfortable');
});
