import { mkdir, readFile, writeFile } from 'node:fs/promises';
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

test('a section is edited in place, and a change on disk meanwhile asks first', async ({
  page,
  daemon,
}) => {
  const seed = await seedProject(daemon, { repository: true });
  const file = join(seed.repository, SPEC);
  await mkdir(dirname(file), { recursive: true });
  await writeFile(file, DOCS[SPEC] ?? '');

  await page.goto(`/docs?path=${encodeURIComponent(SPEC)}`);
  await page.getByRole('button', { name: 'Edit section: Goals' }).click();
  const editor = page.getByRole('textbox', { name: 'Markdown' });
  await expect(editor).toHaveValue('## Goals\n\nShort sign in.\n');
  await editor.fill('## Goals\n\nSign in with one click.\n');
  await page.getByRole('button', { name: 'Save' }).click();
  // while the save runs the read-only editor still holds the same text
  await expect(editor).toHaveCount(0);
  await expect(page.getByText('Sign in with one click.')).toBeVisible();
  expect(await readFile(file, 'utf8')).toBe(
    '# Login design\n\nHow people sign in.\n\n## Goals\n\nSign in with one click.\n\n## Risks\n\nNone.\n',
  );

  await page.getByRole('button', { name: 'Edit section: Risks' }).click();
  const text = await readFile(file, 'utf8');
  await writeFile(file, text.replace('None.', 'Few.'));
  await editor.fill('## Risks\n\nMany.\n');
  await page.getByRole('button', { name: 'Save' }).click();
  const choice = page.getByRole('alertdialog', { name: 'Save conflict' });
  await expect(choice.getByText('The document changed meanwhile.')).toBeVisible();
  await expect(editor).toHaveValue('## Risks\n\nMany.\n');
  expect(await readFile(file, 'utf8')).toContain('Few.');

  await choice.getByRole('button', { name: 'Reload document' }).click();
  await page.getByRole('button', { name: 'Discard' }).click();
  await expect(editor).toHaveValue('## Risks\n\nFew.\n');
  await expect(choice).toHaveCount(0);
});
