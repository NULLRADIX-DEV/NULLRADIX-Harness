import { expect, test } from '../support/fixtures';
import { text } from '../support/json';
import { seedProject } from '../support/seed';

test('an entry is written in a project area, found by search and archived', async ({
  page,
  daemon,
}) => {
  await seedProject(daemon);
  await daemon.api('POST', '/api/v1/memory', {
    kind: 'rule',
    title: 'Use pnpm',
    body: 'Run pnpm install before anything else.',
    scope: 'global',
  });

  await page.goto('/memory');
  await expect(page.getByRole('button', { name: /Use pnpm/ })).toBeVisible();

  await page
    .getByRole('navigation', { name: 'Memory areas' })
    .getByRole('button', { name: /ARC/ })
    .click();
  await expect(page.getByRole('button', { name: /Use pnpm/ })).toBeHidden();
  await page.getByRole('button', { name: 'New entry' }).click();
  const dialog = page.getByRole('dialog', { name: 'New memory entry' });
  await dialog.getByRole('textbox', { name: 'Title' }).fill('Ship small pull requests');
  await dialog.getByRole('textbox', { name: /Body/ }).fill('Small pull requests merge faster.');
  await dialog.getByRole('button', { name: 'Create' }).click();

  const article = page.getByRole('article', { name: /Ship small pull requests/ });
  await expect(article).toBeVisible();
  await expect(page).toHaveURL(/project=ARC/);

  await page.getByRole('searchbox', { name: 'Search memory' }).fill('merge');
  await expect(page.locator('mark').first()).toHaveText('merge');

  await article.getByRole('button', { name: 'Archive' }).click();
  await page.getByRole('tab', { name: 'Archived' }).click();
  await expect(page.getByRole('button', { name: /Ship small pull requests/ })).toBeVisible();
});

test('the entries are a graph of what their texts refer to, and a box opens its entry', async ({
  page,
  daemon,
}) => {
  const notes = text(
    await daemon.api('POST', '/api/v1/memory', {
      kind: 'knowledge',
      title: 'Release notes',
      body: 'What changed in each version.',
      scope: 'global',
    }),
    'id',
  );
  await daemon.api('POST', '/api/v1/memory', {
    kind: 'decision',
    title: 'Release plan',
    body: `Follows [[Release notes]] and the entry ${notes}.\nSee also [[Nowhere]].`,
    scope: 'global',
  });
  await daemon.api('POST', '/api/v1/memory', {
    kind: 'rule',
    title: 'Keep PRs small',
    body: 'Small pull requests merge faster.',
    scope: 'global',
  });

  await page.goto('/memory');
  await page.getByRole('radio', { name: 'Graph' }).click();
  await expect(page).toHaveURL(/view=graph/);

  const graph = page.getByRole('group', { name: 'Memory graph' });
  await expect(graph.getByRole('button')).toHaveCount(3);
  await expect(page.getByText('3 entries')).toBeVisible();
  // the plan names the notes twice, as a link and as an id: one line, the link
  await expect(page.getByText('1 reference', { exact: true })).toBeVisible();
  await expect(page.getByText('1 link without a target')).toBeVisible();
  await expect(page.getByText('1 entry without references')).toBeVisible();

  await page.getByRole('checkbox', { name: /Hide entries without references/ }).check();
  await expect(graph.getByRole('button')).toHaveCount(2);
  await page.getByRole('checkbox', { name: /Hide entries without references/ }).uncheck();

  await graph.getByRole('button', { name: /^Release plan,/ }).click();
  await expect(page).toHaveURL(/entry=/);
  await expect(page.getByRole('article', { name: /Release plan/ })).toBeVisible();

  await page.getByRole('radio', { name: 'Entries' }).click();
  await expect(page).not.toHaveURL(/view=graph/);
  await expect(page.getByRole('button', { name: /Keep PRs small/ })).toBeVisible();
});

test('the memory header keeps its four views and the new button inside a narrow screen', async ({
  page,
  daemon,
}) => {
  await seedProject(daemon);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/memory?project=ARC');
  await expect(page.getByRole('radio', { name: 'Context' })).toBeVisible();
  // the page never scrolls sideways and every control of the header ends inside the screen
  const scrollWidth = await page.evaluate<number>('document.documentElement.scrollWidth');
  expect(scrollWidth).toBeLessThanOrEqual(390);
  for (const control of [
    page.getByRole('radiogroup', { name: 'Memory view' }),
    page.getByRole('button', { name: 'New entry' }),
  ]) {
    const box = await control.boundingBox();
    expect(box).not.toBeNull();
    expect((box?.x ?? 0) + (box?.width ?? 0)).toBeLessThanOrEqual(390);
  }
});
