import { mkdir, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { expect, test } from '../support/fixtures';
import { seedProject } from '../support/seed';

const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';

const DOCS: Record<string, string> = {
  [SPEC]:
    '# Login design\n\nHow people sign in.\n\n## Goals\n\nShort sign in.\n\n## Risks\n\nNone.\n',
  'docs/superpowers/plans/2026-12-01-login.md': '# Login plan\n\nSteps.\n',
  'docs/adr/0001-store.md': '# Use SQLite\n\nOne file.\n',
  'GLOSSARY.md': '# Glossary\n\nTerms.\n',
};

test('a document of the board is opened from the tree and read through its contents', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon, { repository: true });
  for (const [name, content] of Object.entries(DOCS)) {
    const file = join(seed.repository, name);
    await mkdir(dirname(file), { recursive: true });
    await writeFile(file, content);
  }

  await page
    .getByRole('navigation', { name: 'Main navigation' })
    .getByRole('link', { name: 'Docs' })
    .click();
  await expect(page).toHaveURL(/\/docs$/);
  await expect(page.getByText('Choose a document to read.')).toBeVisible();

  const tree = page.getByRole('tree', { name: 'Documents' });
  await tree.getByRole('link', { name: '2026-12-01-login-design.md' }).click();
  await expect(page).toHaveURL(/path=docs%2Fsuperpowers%2Fspecs%2F2026-12-01-login-design\.md/);
  await expect(page.getByRole('heading', { name: 'Goals', level: 2 })).toBeVisible();

  const contents = page.getByRole('navigation', { name: 'Contents' });
  await expect(contents.getByRole('button')).toHaveText(['Login design', 'Goals', 'Risks']);
  await contents.getByRole('button', { name: 'Risks' }).click();
  await expect(page.getByRole('heading', { name: 'Risks' })).toBeInViewport();

  await page.getByRole('searchbox', { name: 'Filter documents' }).fill('sqlite');
  await expect(tree.getByRole('treeitem')).toHaveCount(2);
  await expect(tree.getByRole('link', { name: '0001-store.md' })).toBeVisible();
});

test('a board without a repository says so', async ({ page, daemon }) => {
  await seedProject(daemon);
  await page.goto('/docs');
  await expect(page.getByText('This board has no repository.')).toBeVisible();
});
