import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { USER_ID, boardServer, comment, entry, ticket, type Entry } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { dispatchRun } from '../../test/runFixtures';
import type { Run } from '../runs/queries';
import type { HistoryLine } from '../tickets/queries';
import { NO_BRANCH_REASON, type BranchCommits } from './commitQueries';

const KEY = 'ARC-0001';
const BASE = `/api/v1/tickets/${KEY}`;
const START = Date.now() - 600_000;

function line(
  offset: number,
  field: string,
  from: string | null,
  to: string | null,
  note?: string,
) {
  return {
    at: START + offset,
    actorId: USER_ID,
    actorName: 'Ben',
    field,
    from,
    to,
    ...(note === undefined ? {} : { note }),
  } satisfies HistoryLine;
}

function at(offset: number, body: string, overrides: Partial<ReturnType<typeof comment>> = {}) {
  return { ...comment(KEY, 1, body), createdAt: START + offset, ...overrides };
}

function filled(): Entry {
  return entry(
    ticket(),
    [],
    [
      line(0, 'status', null, 'backlog', 'created'),
      line(10_000, 'question', 'open', 'answered', 'plan: ARC-Q0001 "Which db?"'),
    ],
    [
      at(20_000, 'Please check the login'),
      {
        ...at(30_000, 'Out of retries', { systemMarker: 'abort', authorName: 'dispatcher' }),
        id: '0190a0b0-0000-7000-8000-000000000899',
      },
    ],
  );
}

const RUNS: Run[] = [
  dispatchRun({
    startedAt: START + 31_000,
    finishedAt: START + 40_000,
    status: 'failed',
    error: 'boom',
  }),
];

async function open(item: Entry = filled(), runs: Run[] = RUNS, commits?: () => Response) {
  const fake = boardServer({ entries: [item] });
  fake.api.set('GET /api/v1/runs', () => json(200, { items: runs }));
  if (commits) fake.api.set(`GET ${BASE}/commits`, commits);
  const view = renderApp('/board');
  await show();
  return { fake, view };
}

// A new visit: the page is gone and the same daemon answers again.
async function reopen(view: ReturnType<typeof renderApp>) {
  view.unmount();
  renderApp('/board');
  await show();
}

function historyPanel() {
  return within(screen.getByRole('tabpanel', { name: 'History' }));
}

async function openActivity() {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const dialog = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
  await dialog.findByRole('textbox', { name: 'Title' });
  await userEvent.click(dialog.getByRole('tab', { name: /^Activity/ }));
  return dialog;
}

async function show() {
  const dialog = await openActivity();
  await userEvent.click(dialog.getByRole('tab', { name: 'History' }));
  return dialog.getByRole('tabpanel', { name: 'History' });
}

const HASH = '0123456789abcdef0123456789abcdef01234567';

function commitsAnswer(body: BranchCommits) {
  return () => json(200, body);
}

function titles(): (string | null | undefined)[] {
  const panel = screen.getByRole('tabpanel', { name: 'History' });
  return within(panel)
    .getAllByRole('listitem')
    .map((item) => item.querySelector('.tl-title')?.textContent);
}

const NEWEST_FIRST = [
  'ARC-0001 work failed',
  'ARC-0001 work started',
  'Run aborted',
  'Ben',
  `Question Open ${String.fromCharCode(0x2192)} Answered`,
  'Created in Backlog',
];

describe('TicketTimeline', () => {
  it('merges history, comments, dispatcher notes and runs, newest first', async () => {
    await open();
    await within(screen.getByRole('tabpanel', { name: 'History' })).findByText(
      'Please check the login',
    );

    expect(titles()).toEqual(NEWEST_FIRST);
    const panel = within(screen.getByRole('tabpanel', { name: 'History' }));
    expect(panel.getByText('boom')).toBeInTheDocument();
    expect(panel.getByText('Out of retries')).toBeInTheDocument();
  });

  it('counts each kind on a chip and offers only the kinds that occur', async () => {
    await open();
    const panel = within(screen.getByRole('tabpanel', { name: 'History' }));
    const group = within(await panel.findByRole('group', { name: 'Filter kinds' }));

    expect(group.getAllByRole('button').map((chip) => chip.textContent)).toEqual([
      'Status (1)',
      'Runs (3)',
      'Questions (1)',
      'Comments (1)',
    ]);
    for (const chip of group.getAllByRole('button')) {
      expect(chip).toHaveAttribute('aria-pressed', 'true');
    }
  });

  it('hides the events of a kind and keeps the choice for the next visit', async () => {
    const user = userEvent.setup();
    const { view } = await open();
    await user.click(await screen.findByRole('button', { name: 'Runs (3)' }));

    expect(screen.getByRole('button', { name: 'Runs (3)' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    expect(titles()).toEqual([
      'Ben',
      `Question Open ${String.fromCharCode(0x2192)} Answered`,
      'Created in Backlog',
    ]);
    expect(window.localStorage.getItem('nullradix-timeline-hidden')).toBe('["run"]');

    await reopen(view);
    expect(await screen.findByRole('button', { name: 'Runs (3)' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    expect(titles()).toHaveLength(3);

    await userEvent.click(screen.getByRole('button', { name: 'Runs (3)' }));
    expect(titles()).toEqual(NEWEST_FIRST);
    expect(window.localStorage.getItem('nullradix-timeline-hidden')).toBe('[]');
  });

  it('says so when the filters hide everything', async () => {
    const user = userEvent.setup();
    await open();
    expect(screen.queryByText('All kinds are hidden.')).not.toBeInTheDocument();
    for (const name of ['Status (1)', 'Runs (3)', 'Questions (1)', 'Comments (1)']) {
      await user.click(await screen.findByRole('button', { name }));
    }

    expect(screen.getByText('All kinds are hidden.')).toBeInTheDocument();
    expect(screen.queryByText('No history yet.')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Comments (1)' })).toBeInTheDocument();
  });

  it('says there is no history for a ticket without any', async () => {
    await open(entry(ticket()), []);

    expect(await screen.findByText('No history yet.')).toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'Filter kinds' })?.children).toHaveLength(0);
    expect(screen.queryByText('All kinds are hidden.')).not.toBeInTheDocument();
  });

  it('keeps a hidden kind that no longer occurs without a chip', async () => {
    window.localStorage.setItem('nullradix-timeline-hidden', '["git","comment"]');
    await open();
    const group = within(await screen.findByRole('group', { name: 'Filter kinds' }));

    expect(group.queryByRole('button', { name: /Git/ })).not.toBeInTheDocument();
    expect(group.getByRole('button', { name: 'Comments (1)' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    await userEvent.click(group.getByRole('button', { name: 'Comments (1)' }));
    expect(window.localStorage.getItem('nullradix-timeline-hidden')).toBe('["git"]');
  });

  it('ignores a remembered kind it does not know', async () => {
    window.localStorage.setItem('nullradix-timeline-hidden', '["nothing","run"]');
    await open();
    await screen.findByRole('button', { name: 'Runs (3)' });

    expect(titles()).toHaveLength(3);
    await userEvent.click(screen.getByRole('button', { name: 'Status (1)' }));
    expect(window.localStorage.getItem('nullradix-timeline-hidden')).toBe('["status","run"]');
  });

  it('reverses the order and keeps it for the next visit', async () => {
    const user = userEvent.setup();
    const { view } = await open();
    await user.click(await screen.findByRole('button', { name: 'Order: newest first' }));

    expect(screen.getByRole('button', { name: 'Order: oldest first' })).toBeInTheDocument();
    expect(titles()).toEqual([...NEWEST_FIRST].reverse());
    expect(window.localStorage.getItem('nullradix-timeline-order')).toBe('oldest');

    await reopen(view);
    expect(await screen.findByRole('button', { name: 'Order: oldest first' })).toBeInTheDocument();
    expect(titles()).toEqual([...NEWEST_FIRST].reverse());

    await userEvent.click(screen.getByRole('button', { name: 'Order: oldest first' }));
    expect(titles()).toEqual(NEWEST_FIRST);
  });

  it('opens the comment box from the bar, posts with Ctrl+Enter and closes it', async () => {
    const user = userEvent.setup();
    const { fake } = await open();
    const panel = within(screen.getByRole('tabpanel', { name: 'History' }));
    expect(panel.queryByRole('region', { name: 'Comment composer' })).not.toBeInTheDocument();

    await user.click(await panel.findByRole('button', { name: 'Comment' }));
    const box = await panel.findByRole('textbox', { name: 'New comment' });
    expect(box).toHaveFocus();
    await user.type(box, 'Looks good{Control>}{Enter}{/Control}');

    const [request] = fake.api.requests(`POST ${BASE}/comments`);
    expect(await request?.json()).toEqual({ body: 'Looks good' });
    expect(await panel.findByText('Looks good')).toBeInTheDocument();
    expect(panel.queryByRole('region', { name: 'Comment composer' })).not.toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Comment' })).toHaveFocus();
    expect(panel.getByRole('button', { name: 'Comments (2)' })).toBeInTheDocument();
  });

  it('closes the comment box without posting when cancelled', async () => {
    const user = userEvent.setup();
    const { fake } = await open();
    const panel = within(screen.getByRole('tabpanel', { name: 'History' }));
    await user.click(await panel.findByRole('button', { name: 'Comment' }));
    await user.type(await panel.findByRole('textbox', { name: 'New comment' }), 'never sent');
    await user.click(panel.getByRole('button', { name: 'Cancel' }));

    expect(panel.queryByRole('region', { name: 'Comment composer' })).not.toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Comment' })).toHaveFocus();
    expect(fake.api.requests(`POST ${BASE}/comments`)).toHaveLength(0);
  });

  it('keeps the box open when the daemon refuses the comment', async () => {
    const user = userEvent.setup();
    const { fake } = await open();
    fake.api.set(`POST ${BASE}/comments`, () =>
      problem(422, 'comment-empty', 'the comment is empty'),
    );
    const panel = within(screen.getByRole('tabpanel', { name: 'History' }));
    await user.click(await panel.findByRole('button', { name: 'Comment' }));
    const box = await panel.findByRole('textbox', { name: 'New comment' });
    await user.type(box, 'Refused{Control>}{Enter}{/Control}');

    expect(await screen.findByRole('alert')).toHaveTextContent('A comment needs a text.');
    expect(panel.getByRole('region', { name: 'Comment composer' })).toBeInTheDocument();
    expect(box).toHaveValue('Refused');
  });

  it('links a question line to the question', async () => {
    await open();
    const link = await screen.findByRole('link', { name: 'Open ARC-Q0001' });

    expect(link).toHaveAttribute('href', '/questions?question=ARC-Q0001');
    expect(screen.getAllByRole('link', { name: /^Open / })).toHaveLength(1);
  });

  it('labels each event with its kind for screen readers', async () => {
    await open();
    await historyPanel().findByText('Please check the login');
    const panel = screen.getByRole('tabpanel', { name: 'History' });
    const kinds = within(panel)
      .getAllByRole('listitem')
      .map((item) => item.getAttribute('data-kind'));

    expect(kinds).toEqual(['run', 'run', 'run', 'comment', 'question', 'status']);
    const dot = String.fromCharCode(0xb7);
    const hidden = [...panel.querySelectorAll('.tl-meta .visually-hidden')].map(
      (label) => label.textContent,
    );
    expect(hidden).toEqual([
      `Runs ${dot} `,
      `Runs ${dot} `,
      `Runs ${dot} `,
      `Comments ${dot} `,
      `Questions ${dot} `,
      `Status ${dot} `,
    ]);
  });

  it('starts a long comment folded and unfolds it on request', async () => {
    const long = at(20_000, `${'word '.repeat(150)}end`);
    await open(entry(ticket(), [], [], [long]));
    const more = await screen.findByRole('button', { name: 'Show more' });

    expect(more).toHaveAttribute('aria-expanded', 'false');
    expect(more.previousElementSibling).toHaveAttribute('data-folded', 'true');
    await userEvent.click(more);
    const less = screen.getByRole('button', { name: 'Show less' });
    expect(less).toHaveAttribute('aria-expanded', 'true');
    expect(less.previousElementSibling).toHaveAttribute('data-folded', 'false');
    await userEvent.click(less);
    expect(screen.getByRole('button', { name: 'Show more' })).toBeInTheDocument();
  });

  it('does not fold a short comment', async () => {
    await open();
    await historyPanel().findByText('Please check the login');

    expect(screen.queryByRole('button', { name: 'Show more' })).not.toBeInTheDocument();
  });

  it('folds a long error as well', async () => {
    const reason = Array.from({ length: 12 }, (_, index) => `line ${String(index)}`).join('\n');
    const item = entry(
      ticket(),
      [],
      [],
      [{ ...at(1_000, reason, { systemMarker: 'abort', authorName: 'dispatcher' }) }],
    );
    await open(item);

    expect(await screen.findByRole('button', { name: 'Show more' })).toBeInTheDocument();
  });

  describe('with commits', () => {
    const FOUND: BranchCommits = {
      status: 'ok',
      commits: [
        { hash: HASH, author: 'Ann', at: START + 25_000, subject: 'Fix the login' },
        { hash: 'f'.repeat(40), author: 'Cy', at: START + 5_000, subject: 'Add the form' },
      ],
    };

    it('lists them under Git among the other events, newest first', async () => {
      await open(filled(), RUNS, commitsAnswer(FOUND));
      const panel = within(screen.getByRole('tabpanel', { name: 'History' }));
      await panel.findByText('Fix the login');

      expect(titles()).toEqual([
        'ARC-0001 work failed',
        'ARC-0001 work started',
        'Run aborted',
        'Fix the login',
        'Ben',
        `Question Open ${String.fromCharCode(0x2192)} Answered`,
        'Add the form',
        'Created in Backlog',
      ]);
      const item = panel.getByText('Fix the login').closest('li');
      expect(item).toHaveAttribute('data-kind', 'git');
      expect(item?.querySelector('.tl-meta')).toHaveTextContent(
        `Git ${String.fromCharCode(0xb7)} Commit 012345678 ${String.fromCharCode(0xb7)} Ann`,
      );
      expect(panel.getByRole('button', { name: 'Git (2)' })).toHaveAttribute(
        'aria-pressed',
        'true',
      );
      expect(panel.queryByText(/Commits cannot be read/)).not.toBeInTheDocument();
    });

    it('hides them with the Git chip', async () => {
      await open(filled(), RUNS, commitsAnswer(FOUND));
      await userEvent.click(await screen.findByRole('button', { name: 'Git (2)' }));

      expect(titles()).toEqual(NEWEST_FIRST);
    });

    it.each(['unavailable', 'failed'] as const)(
      'notes why a %s read shows none, next to the rest of the history',
      async (status) => {
        await open(
          filled(),
          RUNS,
          commitsAnswer({ status, commits: [], reason: 'the branch is not in the repository' }),
        );

        expect(await historyPanel().findByText(/^Commits cannot be read/)).toHaveTextContent(
          'Commits cannot be read: the branch is not in the repository',
        );
        expect(titles()).toEqual(NEWEST_FIRST);
      },
    );

    it('says nothing for a ticket that never had a branch', async () => {
      await open(
        filled(),
        RUNS,
        commitsAnswer({ status: 'unavailable', commits: [], reason: NO_BRANCH_REASON }),
      );
      await historyPanel().findByText('Please check the login');

      expect(screen.queryByText(/Commits cannot be read/)).not.toBeInTheDocument();
    });

    it('notes a request that failed', async () => {
      await open(filled(), RUNS, () => problem(503, 'runner-unavailable', 'no runner'));

      expect(await historyPanel().findByText(/^Commits cannot be read/)).toHaveTextContent(
        'Commits cannot be read: the request failed',
      );
    });

    it('reads them only once the history is shown', async () => {
      const fake = boardServer({ entries: [filled()] });
      fake.api.set('GET /api/v1/runs', () => json(200, { items: RUNS }));
      fake.api.set(`GET ${BASE}/commits`, commitsAnswer(FOUND));
      renderApp('/board');
      const dialog = await openActivity();
      await dialog.findByRole('tab', { name: 'History' });
      expect(fake.api.requests(`GET ${BASE}/commits`)).toHaveLength(0);

      await userEvent.click(dialog.getByRole('tab', { name: 'History' }));
      await dialog.findByText('Fix the login');
      expect(fake.api.requests(`GET ${BASE}/commits`)).toHaveLength(1);
    });
  });
});
