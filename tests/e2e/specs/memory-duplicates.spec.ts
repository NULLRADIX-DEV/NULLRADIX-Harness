import { expect, test } from '../support/fixtures';
import { text } from '../support/json';
import type { Daemon } from '../support/daemon';

const LESSON =
  'Heredocs unescape backslashes in the Bash tool, so write files that contain backslashes ' +
  'with the Write or Edit tools instead of a shell heredoc.';

async function project(daemon: Daemon, key: string): Promise<void> {
  await daemon.api('POST', '/api/v1/projects', { key, name: key });
}

async function note(daemon: Daemon, key: string | null, title: string, body: string) {
  return text(
    await daemon.api('POST', '/api/v1/memory', {
      kind: 'experience',
      title,
      body,
      ...(key === null ? { scope: 'global' } : { scope: 'project', project: key }),
    }),
    'id',
  );
}

test('duplicates are found across projects, merged and lifted to General, also on a narrow screen', async ({
  page,
  daemon,
}) => {
  await project(daemon, 'ARC');
  await project(daemon, 'BOX');
  await note(daemon, 'ARC', 'Heredoc escapes', LESSON);
  await note(daemon, 'BOX', 'Heredoc and backslashes', LESSON.replace('tools', 'tool'));
  await note(daemon, 'BOX', 'Release steps', 'Sign the installer, then announce the version.');
  await note(daemon, null, 'Commit style', 'Commits are one short sentence in English.');
  await note(daemon, 'ARC', 'Commit style', 'Commits are one short sentence in English.');

  await page.goto('/memory');
  await page.getByRole('radio', { name: 'Duplicates' }).click();
  await expect(page).toHaveURL(/view=duplicates/);
  const groups = page.getByRole('list', { name: 'Duplicate groups' });
  await expect(groups.getByRole('listitem')).toHaveCount(2);
  const lesson = groups.getByRole('listitem').filter({ hasText: 'backslashes' });
  await expect(lesson).toContainText('2 entries, ');
  // two projects share no scope, so merging is off and lifting is the way
  await expect(
    lesson.getByRole('button', { name: 'Merge into the one that stays' }),
  ).toBeDisabled();

  // the header wraps, and nothing sticks out on a phone
  await page.setViewportSize({ width: 390, height: 844 });
  const overflow = await page.evaluate<number>(
    'document.documentElement.scrollWidth - document.documentElement.clientWidth',
  );
  expect(overflow).toBeLessThanOrEqual(0);
  await page.setViewportSize({ width: 1280, height: 800 });

  // the pair with General: merge into the General entry
  const commit = groups.getByRole('listitem', { name: '2 entries, 100% alike' });
  await expect(commit).toContainText('Commit style');
  await commit.getByRole('button', { name: 'Merge into the one that stays' }).click();
  const dialog = page.getByRole('alertdialog', { name: 'Merge duplicates' });
  await expect(dialog).toContainText('archive 1 other entry');
  await dialog.getByRole('button', { name: 'Merge and archive' }).click();
  await expect(groups.getByRole('listitem')).toHaveCount(1);

  // the lesson of two projects goes to General
  await groups.getByRole('button', { name: 'Lift to General' }).click();
  await page
    .getByRole('alertdialog', { name: 'Lift to General' })
    .getByRole('button', { name: 'Lift and archive' })
    .click();
  await expect(page.getByText('No duplicates found.')).toBeVisible();

  await page.getByRole('radio', { name: 'Entries' }).click();
  await expect(page.getByRole('button', { name: /Heredoc escapes/ })).toBeVisible();
  await page.goto('/memory?project=BOX');
  await page.getByRole('tab', { name: 'Archived' }).click();
  await expect(page.getByRole('button', { name: /Heredoc and backslashes/ })).toBeVisible();
});

test('a group marked as not duplicates stays away', async ({ page, daemon }) => {
  await project(daemon, 'ARC');
  await note(daemon, 'ARC', 'Heredoc escapes', LESSON);
  await note(daemon, null, 'Heredoc rule', LESSON);
  await page.goto('/memory?view=duplicates');
  await page.getByRole('button', { name: 'Not duplicates' }).click();
  await expect(page.getByText('No duplicates found.')).toBeVisible();
  await page.reload();
  await expect(page.getByText('No duplicates found.')).toBeVisible();
});
