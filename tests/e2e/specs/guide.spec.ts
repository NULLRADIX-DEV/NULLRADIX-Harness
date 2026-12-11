import { expect, test } from '../support/fixtures';

test('the guide opens at the setup that the first start guide links to', async ({ page }) => {
  await page.goto('/guide#setup');

  const heading = page.getByRole('heading', { level: 2, name: 'Setup' });
  await expect(heading).toBeFocused();
  await expect(heading).toBeInViewport();
  await expect(page.getByRole('heading', { level: 2, name: 'Workflow' })).not.toBeInViewport();
});

test('a jump link brings its section into view and a way of a step swaps the command', async ({
  page,
}) => {
  await page.goto('/guide');
  const nav = page.getByRole('navigation', { name: 'Main navigation' });
  await expect(nav.getByRole('link', { name: 'Guide' })).toHaveAttribute('aria-current', 'page');

  await page
    .getByRole('navigation', { name: 'Sections of the guide' })
    .getByRole('link', { name: 'Dispatcher' })
    .click();
  const heading = page.getByRole('heading', { level: 2, name: 'Dispatcher' });
  await expect(heading).toBeFocused();
  await expect(heading).toBeInViewport();

  await page.goto('/guide#workflow');
  const clarify = page.getByRole('listitem').filter({ hasText: 'Clarify the idea' });
  await expect(clarify.getByText('/nullradix:grill')).toBeVisible();
  await clarify.getByRole('radio', { name: 'Wayfinder' }).click();
  await expect(clarify.getByText('/nullradix:wayfinder')).toBeVisible();
  await expect(clarify.getByText('/nullradix:grill')).toHaveCount(0);
});
