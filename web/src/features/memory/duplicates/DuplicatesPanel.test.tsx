import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json, problem } from '../../../test/fakeApi';
import { memoryServer } from '../../../test/memoryServer';
import { renderApp } from '../../../test/renderApp';
import type { DuplicateEntry, DuplicateList } from './queries';

const DUPLICATES = '/api/v1/memory/duplicates';
const TEXT = 'Heredocs unescape backslashes in the Bash tool.\nWrite files with the Write tool.';

function entry(overrides: Partial<DuplicateEntry> = {}): DuplicateEntry {
  return {
    id: 'm-1',
    scope: 'project',
    projectId: 'p-1',
    projectKey: 'ARC',
    boardId: null,
    kind: 'experience',
    title: 'Heredoc escapes',
    text: TEXT,
    fromFile: false,
    version: 1,
    ...overrides,
  };
}

const GENERAL = entry({
  id: 'g-1',
  scope: 'global',
  projectId: null,
  projectKey: null,
  title: 'Heredoc rule',
  text: `${TEXT}\nA third line only General has.`,
});
const ARC = entry({ id: 'a-1' });
const ARC2 = entry({ id: 'a-2', fromFile: true });
const BOX = entry({ id: 'b-1', projectKey: 'BOX', projectId: 'p-2', fromFile: true });

function radioAt(
  group: { getAllByRole: (role: 'radio') => HTMLElement[] },
  index: number,
): HTMLElement {
  const radio = group.getAllByRole('radio')[index];
  if (radio === undefined) throw new Error(`no entry ${String(index)}`);
  return radio;
}

function sameProject(): DuplicateList {
  return list({ clusters: [{ similarity: 84, entries: [ARC, ARC2], more: 0 }] });
}

function list(overrides: Partial<DuplicateList> = {}): DuplicateList {
  return {
    clusters: [{ similarity: 84, entries: [ARC, BOX], more: 0 }],
    truncated: false,
    scanned: 12,
    threshold: 60,
    ...overrides,
  };
}

describe('the duplicates view', () => {
  it('lists a cluster with its similarity, areas and a comparison', async () => {
    memoryServer({ [`GET ${DUPLICATES}`]: () => json(200, list()) });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    const groups = within(await screen.findByRole('list', { name: 'Duplicate groups' }));
    const group = within(groups.getByRole('listitem'));
    expect(group.getByRole('heading', { name: '2 entries, 84% alike' })).toBeInTheDocument();
    expect(group.getAllByRole('radio')).toHaveLength(2);
    // the first entry stays by default
    expect(group.getAllByRole('radio')[0]).toBeChecked();
    expect(group.getByText('From a file')).toBeInTheDocument();
    expect(screen.getByText(/12 entries compared/)).toBeInTheDocument();
    // the areas and the new-entry button belong to entries
    expect(screen.queryByRole('navigation', { name: /areas/i })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'New entry' })).toBeDisabled();
    await user.click(group.getByText(/Compare .* with the entry that stays/));
    expect(group.getByText('The text is the same.')).toBeInTheDocument();
  });

  it('shows a line diff against the entry that stays', async () => {
    memoryServer({
      [`GET ${DUPLICATES}`]: () =>
        json(200, list({ clusters: [{ similarity: 70, entries: [GENERAL, ARC], more: 0 }] })),
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    await user.click(await screen.findByText(/Compare .* with the entry that stays/));
    const diff = screen.getByLabelText('Changes in Heredoc escapes');
    expect(diff).toHaveTextContent('Heredoc rule');
    expect(diff).toHaveTextContent('A third line only General has.');
  });

  it('says so when nothing is alike and when the scan was cut', async () => {
    memoryServer({
      [`GET ${DUPLICATES}`]: () => json(200, list({ clusters: [], truncated: true })),
    });
    renderApp('/memory?view=duplicates');
    expect(await screen.findByText('No duplicates found.')).toBeInTheDocument();
    expect(screen.getByText(/Not every entry was compared/)).toBeInTheDocument();
  });

  it('merges into the chosen entry after a confirmation', async () => {
    let sent: unknown = null;
    memoryServer({
      [`GET ${DUPLICATES}`]: () => json(200, sameProject()),
      [`POST ${DUPLICATES}/merge`]: async (request) => {
        sent = await request.json();
        return json(200, { entryId: 'b-1', archived: 1 });
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    const group = within(await screen.findByRole('listitem', { name: '2 entries, 84% alike' }));
    await user.click(radioAt(group, 1));
    await user.click(group.getByRole('button', { name: 'Merge into the one that stays' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Merge duplicates' }));
    expect(
      dialog.getByText(/Keep "Heredoc escapes" and archive 1 other entry/),
    ).toBeInTheDocument();
    // an entry that follows a file is archived here only
    expect(dialog.getByText(/The file is not changed/)).toBeInTheDocument();
    expect(sent).toBeNull();
    await user.click(dialog.getByRole('button', { name: 'Merge and archive' }));
    await screen.findByRole('list', { name: 'Duplicate groups' });
    expect(sent).toEqual({
      keeper: { id: 'a-2', version: 1 },
      others: [{ id: 'a-1', version: 1 }],
    });
  });

  it('cancels without sending anything', async () => {
    let calls = 0;
    memoryServer({
      [`GET ${DUPLICATES}`]: () => json(200, sameProject()),
      [`POST ${DUPLICATES}/merge`]: () => {
        calls += 1;
        return json(200, { entryId: 'a-1', archived: 1 });
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    await user.click(await screen.findByRole('button', { name: 'Merge into the one that stays' }));
    await user.click(await screen.findByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(calls).toBe(0);
  });

  it('lifts to General and says what is archived', async () => {
    let sent: unknown = null;
    memoryServer({
      [`GET ${DUPLICATES}`]: () => json(200, list()),
      [`POST ${DUPLICATES}/lift`]: async (request) => {
        sent = await request.json();
        return json(200, { entryId: 'g-9', archived: 2 });
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    await user.click(await screen.findByRole('button', { name: 'Lift to General' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Lift to General' }));
    expect(dialog.getByText(/an entry of General and archive its 2 copies/)).toBeInTheDocument();
    await user.click(dialog.getByRole('button', { name: 'Lift and archive' }));
    await screen.findByRole('list', { name: 'Duplicate groups' });
    expect(sent).toEqual({
      source: { id: 'a-1', version: 1 },
      others: [{ id: 'b-1', version: 1 }],
    });
  });

  it('does not offer a lift for entries that are all in General', async () => {
    memoryServer({
      [`GET ${DUPLICATES}`]: () =>
        json(
          200,
          list({
            clusters: [
              { similarity: 90, entries: [GENERAL, entry({ ...GENERAL, id: 'g-2' })], more: 0 },
            ],
          }),
        ),
    });
    renderApp('/memory?view=duplicates');
    expect(await screen.findByRole('button', { name: 'Lift to General' })).toBeDisabled();
  });

  it('shows the refusal of a merge in the dialog', async () => {
    memoryServer({
      [`GET ${DUPLICATES}`]: () => json(200, sameProject()),
      [`POST ${DUPLICATES}/merge`]: () => problem(409, 'memory-link-loop', 'loop'),
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    await user.click(await screen.findByRole('button', { name: 'Merge into the one that stays' }));
    await user.click(await screen.findByRole('button', { name: 'Merge and archive' }));
    expect(
      await screen.findByText(/already replaces the one that should stay/),
    ).toBeInTheDocument();
    expect(screen.getByRole('alertdialog')).toBeInTheDocument();
  });

  it('marks all entries of a group as not duplicates', async () => {
    let sent: unknown = null;
    memoryServer({
      [`GET ${DUPLICATES}`]: () => json(200, list()),
      [`POST ${DUPLICATES}/dismiss`]: async (request) => {
        sent = await request.json();
        return new Response(null, { status: 204 });
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    await user.click(await screen.findByRole('button', { name: 'Not duplicates' }));
    await screen.findByRole('list', { name: 'Duplicate groups' });
    expect(sent).toEqual({ ids: ['a-1', 'b-1'] });
  });

  it('words a larger group by its weakest tie and says when only some are shown', async () => {
    const third = entry({ id: 'c-1', projectKey: 'CAR', projectId: 'p-3' });
    memoryServer({
      [`GET ${DUPLICATES}`]: () =>
        json(
          200,
          list({
            clusters: [{ similarity: 71, entries: [GENERAL, ARC, third], more: 4 }],
          }),
        ),
    });
    renderApp('/memory?view=duplicates');
    const group = within(
      await screen.findByRole('listitem', {
        name: '7 entries, each at least 71% like another one',
      }),
    );
    expect(group.getByText(/Only 3 of 7 entries are shown/)).toBeInTheDocument();
  });

  it('does not merge into an entry that covers less than the others', async () => {
    memoryServer({
      [`GET ${DUPLICATES}`]: () =>
        json(200, list({ clusters: [{ similarity: 84, entries: [ARC, BOX, GENERAL], more: 0 }] })),
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    const merge = await screen.findByRole('button', { name: 'Merge into the one that stays' });
    expect(merge).toBeDisabled();
    expect(screen.getByText(/Lift to General instead/)).toBeInTheDocument();
    // a General entry covers the others
    await user.click(radioAt(within(screen.getByRole('listitem')), 2));
    expect(merge).toBeEnabled();
    expect(screen.queryByText(/Lift to General instead/)).not.toBeInTheDocument();
  });

  it('keeps the General entry of a group when lifting', async () => {
    const user = userEvent.setup();
    memoryServer({
      [`GET ${DUPLICATES}`]: () =>
        json(200, list({ clusters: [{ similarity: 84, entries: [GENERAL, BOX], more: 0 }] })),
    });
    renderApp('/memory?view=duplicates');
    const group = within(await screen.findByRole('listitem'));
    await user.click(radioAt(group, 1));
    await user.click(group.getByRole('button', { name: 'Lift to General' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Lift to General' }));
    expect(dialog.getByText(/Keep "Heredoc rule" and archive 1 other entry/)).toBeInTheDocument();
    expect(dialog.queryByText(/does not follow the file/)).not.toBeInTheDocument();
  });

  it('warns that the copy of a file entry in General does not follow its file', async () => {
    const user = userEvent.setup();
    memoryServer({ [`GET ${DUPLICATES}`]: () => json(200, list()) });
    renderApp('/memory?view=duplicates');
    const group = within(await screen.findByRole('listitem'));
    await user.click(radioAt(group, 1));
    await user.click(group.getByRole('button', { name: 'Lift to General' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Lift to General' }));
    expect(dialog.getByText(/does not follow the file/)).toBeInTheDocument();
  });

  it('scans again only when asked, and then without the cache of the last scan', async () => {
    const scans: string[] = [];
    memoryServer({
      [`GET ${DUPLICATES}`]: (request) => {
        scans.push(new URL(request.url).search);
        return json(200, list());
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?view=duplicates');
    await user.click(await screen.findByRole('button', { name: 'Scan again' }));
    await screen.findByRole('button', { name: 'Scan again' });
    expect(scans).toEqual(['', '?force=true']);
  });

  it('only shows the view in General', async () => {
    memoryServer({ [`GET ${DUPLICATES}`]: () => json(200, list()) });
    renderApp('/memory?project=ARC&view=duplicates');
    // the views of a project show once the project is known
    await screen.findByRole('radio', { name: 'Code' });
    expect(screen.queryByRole('radio', { name: 'Duplicates' })).not.toBeInTheDocument();
    expect(screen.queryByRole('list', { name: 'Duplicate groups' })).not.toBeInTheDocument();
  });
});
