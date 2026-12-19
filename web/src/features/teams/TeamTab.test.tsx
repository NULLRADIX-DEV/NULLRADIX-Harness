import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent, type UserEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import { problem } from '../../test/fakeApi';
import { boardServer } from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { renderApp } from '../../test/renderApp';
import { KEY, messageOf, teamOf, teamRoutes } from '../../test/teamBoardServer';
import { DOT } from './labels';
import { clearTeamDrafts } from './TeamTab';
import type { Team } from './queries';

let user: UserEvent;

beforeEach(() => {
  user = userEvent.setup({ delay: null });
  clearTeamDrafts();
});

async function openTeam(
  team: Team,
  messages = [messageOf(1, 'Part one is built')],
  options: { tab?: boolean; tweak?: (board: ReturnType<typeof boardServer>) => void } = {},
) {
  const board = boardServer();
  const daemon = teamRoutes(team, messages);
  for (const [route, handler] of Object.entries(daemon.routes)) board.api.set(route, handler);
  options.tweak?.(board);
  renderApp('/board');
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await user.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
  const tab = await panel.findByRole('tab', { name: 'Team' });
  if (options.tab !== false) await user.click(tab);
  return { panel, daemon, board, tab };
}

const held = () => teamOf({ state: 'held', holdReason: 'Budget reached at 100%' });

describe('Team tab', () => {
  it('has no Team tab for a ticket without a team', async () => {
    const board = boardServer();
    board.api.set(
      'GET /api/v1/teams',
      () =>
        new Response(JSON.stringify({ items: [] }), {
          headers: { 'content-type': 'application/json' },
        }),
    );
    renderApp('/board');
    const backlog = await screen.findByRole('region', { name: 'Backlog' });
    await user.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
    const panel = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
    await panel.findByRole('tab', { name: 'Comments (0)' });
    expect(panel.queryByRole('tab', { name: 'Team' })).not.toBeInTheDocument();
  });

  it('shows the parts, the members of each round and the verdicts', async () => {
    const team = teamOf({
      round: 2,
      parts: [
        {
          round: 2,
          position: 0,
          title: 'Add the route',
          brief: 'b',
          touches: [],
          state: 'built',
          attempts: 2,
          branch: 'team/arc-1/p1',
        },
      ],
      members: [
        {
          runId: '0190a0b0-0000-7000-8000-0000000000f1',
          role: 'builder',
          slot: 0,
          part: 0,
          round: 2,
          step: 'fix',
        },
        {
          runId: '0190a0b0-0000-7000-8000-0000000000f2',
          role: 'reviewer',
          slot: 1,
          round: 1,
          step: 'review',
          focus: 'security',
          settledAt: 5,
        },
      ],
      rounds: [{ round: 1, verdict: 'changes' }, { round: 2 }],
    });
    const { panel } = await openTeam(team);
    const parts = await panel.findByRole('list', { name: 'Parts' });
    expect(within(parts).getByText('1. Add the route')).toBeInTheDocument();
    expect(within(parts).getByText('team/arc-1/p1')).toBeInTheDocument();
    expect(within(parts).getByText('2 attempts')).toBeInTheDocument();
    const second = panel.getByRole('list', { name: 'Members of round 2' });
    expect(within(second).getByText('Fixing 1')).toBeInTheDocument();
    const first = panel.getByRole('list', { name: 'Members of round 1' });
    expect(within(first).getByText('Reviewing (security)')).toBeInTheDocument();
    const rounds = panel.getByRole('list', { name: 'Round history' });
    expect(within(rounds).getByText('Changes requested')).toBeInTheDocument();
  });

  it('posts a chat message as the person and clears the box', async () => {
    const { panel, daemon } = await openTeam(teamOf());
    expect(await panel.findByText('Part one is built')).toBeInTheDocument();
    const box = panel.getByRole('textbox', { name: 'Message to the team' });
    expect(panel.getByRole('button', { name: 'Send' })).toBeDisabled();
    await user.type(box, 'Use the shared helper');
    await user.click(panel.getByRole('button', { name: 'Send' }));
    expect(await panel.findByText('Use the shared helper')).toBeInTheDocument();
    expect(daemon.posted).toEqual(['Use the shared helper']);
    expect(box).toHaveValue('');
  });

  it('sends with Ctrl+Enter', async () => {
    const { panel, daemon } = await openTeam(teamOf());
    await user.type(
      await panel.findByRole('textbox', { name: 'Message to the team' }),
      'Go on{Control>}{Enter}{/Control}',
    );
    await waitFor(() => {
      expect(daemon.posted).toEqual(['Go on']);
    });
  });

  it('follows live changes of the channel and of the team', async () => {
    const { panel, daemon } = await openTeam(teamOf());
    await panel.findByText('Part one is built');
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    daemon.say(messageOf(2, 'Reviewer found a gap', { role: 'reviewer', kind: 'finding' }));
    daemon.change({ state: 'reviewing' });
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 7, entity: 'team-message', entityId: 'x', op: 'insert', at: 2 },
        '7',
      );
      FakeEventSource.latest().emit(
        'change',
        { seq: 8, entity: 'team', entityId: 'x', op: 'update', at: 2 },
        '8',
      );
    });
    expect(await panel.findByText('Reviewer found a gap')).toBeInTheDocument();
    expect(await panel.findByText('Reviewing')).toBeInTheDocument();
    // only the news is read: after the last known message
    expect(daemon.reads.at(-1)).toBe(1);
  });

  it('shows the budget bars against what the members spent, and none without a budget', async () => {
    const { panel } = await openTeam(
      teamOf({ budgetCents: 500, spentCents: 450, budgetTokens: 1000, spentTokens: 100 }),
    );
    const cost = await panel.findByRole('progressbar', { name: 'Cost budget' });
    expect(cost).toHaveAttribute('aria-valuenow', '90');
    expect(cost).toHaveAttribute('aria-valuetext', '$4.50 of $5.00');
    expect(cost).toHaveClass('is-warning');
    expect(panel.getByRole('progressbar', { name: 'Token budget' })).toHaveAttribute(
      'aria-valuenow',
      '10',
    );
  });

  it('shows no budget bar for a team without a budget', async () => {
    const { panel } = await openTeam(teamOf({ spentCents: 450 }));
    await panel.findByText('Round 1 of 3');
    expect(panel.queryByRole('progressbar')).not.toBeInTheDocument();
  });

  it('stops the team after a confirmation with the version it saw', async () => {
    const { panel, daemon } = await openTeam(teamOf());
    await user.click(await panel.findByRole('button', { name: 'Stop' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Stop the team?' }));
    await user.click(dialog.getByRole('button', { name: 'Stop team' }));
    await waitFor(() => {
      expect(daemon.stops).toEqual([4]);
    });
    expect(await panel.findByText('Stopped')).toBeInTheDocument();
    expect(panel.queryByRole('button', { name: 'Stop' })).not.toBeInTheDocument();
  });

  it('says so when the team changed under a stop', async () => {
    const { panel, daemon } = await openTeam(teamOf());
    daemon.refuseWith(409, 'version-conflict');
    await user.click(await panel.findByRole('button', { name: 'Stop' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Stop the team?' }));
    await user.click(dialog.getByRole('button', { name: 'Stop team' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('The team changed meanwhile.');
  });

  it('offers resume actions only for a blocked or held team', async () => {
    const { panel } = await openTeam(teamOf());
    await panel.findByRole('button', { name: 'Stop' });
    expect(panel.queryByRole('button', { name: 'One more round' })).not.toBeInTheDocument();
    expect(panel.queryByRole('button', { name: 'Raise budget' })).not.toBeInTheDocument();
  });

  it('shows why a held team waits and starts one more round', async () => {
    const { panel, daemon } = await openTeam(held());
    expect(await panel.findByText('Budget reached at 100%')).toBeInTheDocument();
    await user.click(panel.getByRole('button', { name: 'One more round' }));
    await waitFor(() => {
      expect(daemon.resumes).toEqual([{ version: 4, extraRound: true }]);
    });
    await waitFor(() => {
      expect(panel.queryByRole('button', { name: 'One more round' })).not.toBeInTheDocument();
    });
  });

  it.each([
    ['team-rounds-used-up', 409, 'The rounds are used up'],
    ['team-no-round-to-start', 409, 'No round ended with findings'],
    ['team-not-resumable', 409, 'Only a blocked or held team'],
    ['team-resume-refused', 409, 'The team cannot go on'],
    ['team-budget-reached', 409, 'The budget is spent already'],
    ['team-rounds-max', 422, 'at most 10 rounds'],
    ['version-conflict', 409, 'The team changed meanwhile'],
  ])('explains %s for one more round', async (code, status, text) => {
    const { panel, daemon } = await openTeam(held());
    daemon.refuseWith(status, code);
    await user.click(await panel.findByRole('button', { name: 'One more round' }));
    expect(await panel.findByRole('alert')).toHaveTextContent(text);
  });

  it('raises the budget in dollars and resumes', async () => {
    const { panel, daemon } = await openTeam({ ...held(), budgetCents: 500 });
    await user.click(await panel.findByRole('button', { name: 'Raise budget' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Raise the budget' }));
    const field = dialog.getByRole('textbox', { name: 'Cost budget in dollars' });
    expect(field).toHaveValue('5.00');
    await user.clear(field);
    await user.type(field, '12.5');
    await user.click(dialog.getByRole('button', { name: 'Raise and resume' }));
    await waitFor(() => {
      expect(daemon.resumes).toEqual([{ version: 4, budgetCents: 1250 }]);
    });
  });

  it('refuses a bad amount in the field and shows the daemon refusals', async () => {
    const { panel, daemon } = await openTeam({ ...held(), budgetCents: 500 });
    await user.click(await panel.findByRole('button', { name: 'Raise budget' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Raise the budget' }));
    const field = dialog.getByRole('textbox', { name: 'Cost budget in dollars' });
    await user.clear(field);
    await user.type(field, 'much');
    expect(field).toBeInvalid();
    expect(dialog.getByRole('button', { name: 'Raise and resume' })).toBeDisabled();
    await user.clear(field);
    await user.type(field, '6');
    daemon.refuseWith(409, 'team-budget-reached');
    await user.click(dialog.getByRole('button', { name: 'Raise and resume' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('The budget is spent already');
  });
});

describe('Team tab details', () => {
  const TEAM_ROUTE = `GET /api/v1/tickets/${KEY}/team`;

  it('shows the conflict of a budget raise in the dialog', async () => {
    const { panel, daemon } = await openTeam({ ...held(), budgetCents: 500 });
    await user.click(await panel.findByRole('button', { name: 'Raise budget' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Raise the budget' }));
    const field = dialog.getByRole('textbox', { name: 'Cost budget in dollars' });
    await user.clear(field);
    await user.type(field, '6');
    daemon.refuseWith(409, 'version-conflict');
    await user.click(dialog.getByRole('button', { name: 'Raise and resume' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('The team changed meanwhile.');
  });

  it('keeps the loaded tab and its draft when a reload fails', async () => {
    const { panel, daemon, board } = await openTeam(teamOf());
    await user.type(await panel.findByRole('textbox', { name: 'Message to the team' }), 'draft');
    board.api.set(TEAM_ROUTE, () => problem(500, 'boom', 'down'));
    daemon.change({ state: 'reviewing' });
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 9, entity: 'team', entityId: 'x', op: 'update', at: 2 },
        '9',
      );
    });
    expect(await panel.findByRole('alert')).toHaveTextContent('Could not load the team.');
    expect(panel.getByRole('textbox', { name: 'Message to the team' })).toHaveValue('draft');
  });

  it('keeps a typed draft over a tab switch and drops it after sending', async () => {
    const { panel, daemon } = await openTeam(teamOf());
    await user.type(await panel.findByRole('textbox', { name: 'Message to the team' }), 'keep me');
    await user.click(panel.getByRole('tab', { name: 'Comments (0)' }));
    await user.click(panel.getByRole('tab', { name: 'Team' }));
    const box = await panel.findByRole('textbox', { name: 'Message to the team' });
    expect(box).toHaveValue('keep me');
    await user.click(panel.getByRole('button', { name: 'Send' }));
    await waitFor(() => {
      expect(daemon.posted).toEqual(['keep me']);
    });
    await user.click(panel.getByRole('tab', { name: 'Comments (0)' }));
    await user.click(panel.getByRole('tab', { name: 'Team' }));
    expect(await panel.findByRole('textbox', { name: 'Message to the team' })).toHaveValue('');
  });

  it('has the log region before the first message arrives', async () => {
    const { panel } = await openTeam(teamOf(), []);
    expect(await panel.findByRole('log', { name: 'Channel' })).toBeInTheDocument();
    expect(panel.getByText('No messages yet.')).toBeInTheDocument();
  });

  it('says why the team cannot be read instead of loading forever', async () => {
    const { panel } = await openTeam(teamOf(), undefined, {
      tweak: (board) => {
        board.api.set(TEAM_ROUTE, () => problem(404, 'team-not-found', 'none'));
      },
    });
    expect(await panel.findByRole('alert')).toHaveTextContent('This ticket has no team.');
    expect(panel.queryByText('Loading the team...')).not.toBeInTheDocument();
  });

  it('asks to discard only what was changed in the budget fields', async () => {
    const { panel } = await openTeam({ ...held(), budgetCents: 500 });
    await user.click(await panel.findByRole('button', { name: 'Raise budget' }));
    let dialog = within(await screen.findByRole('dialog', { name: 'Raise the budget' }));
    await user.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: 'Raise the budget' })).not.toBeInTheDocument();

    await user.click(panel.getByRole('button', { name: 'Raise budget' }));
    dialog = within(await screen.findByRole('dialog', { name: 'Raise the budget' }));
    await user.type(dialog.getByRole('textbox', { name: 'Cost budget in dollars' }), '1');
    await user.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(await screen.findByText('Discard the input?')).toBeInTheDocument();
  });

  it('reads the team only while its tab is shown', async () => {
    const { panel, board, tab } = await openTeam(teamOf(), undefined, { tab: false });
    await panel.findByRole('tab', { name: 'Comments (0)' });
    expect(board.api.requests(TEAM_ROUTE)).toHaveLength(0);
    await user.click(tab);
    await panel.findByText('Round 1 of 3');
    expect(board.api.requests(TEAM_ROUTE).length).toBeGreaterThan(0);
  });

  it('moves the focus to the state when the used button goes away', async () => {
    const { panel, daemon } = await openTeam(held());
    await user.click(await panel.findByRole('button', { name: 'One more round' }));
    await waitFor(() => {
      expect(daemon.resumes).toHaveLength(1);
    });
    await waitFor(() => {
      expect(panel.getByRole('group', { name: 'Team status' })).toHaveFocus();
    });
  });

  it('moves the focus to the state after a confirmed stop and names the Planned column', async () => {
    const { panel } = await openTeam(teamOf());
    await user.click(await panel.findByRole('button', { name: 'Stop' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Stop the team?' }));
    expect(dialog.getByText(/goes back to Planned and keeps its branch/)).toBeInTheDocument();
    await user.click(dialog.getByRole('button', { name: 'Stop team' }));
    await waitFor(() => {
      expect(panel.getByRole('group', { name: 'Team status' })).toHaveFocus();
    });
  });

  it('names members by seat, shows the addressee, kinds and the channel limits', async () => {
    const run = '0190a0b0-0000-7000-8000-0000000000f9';
    const team = teamOf({
      members: [
        { runId: run, role: 'reviewer', slot: 1, round: 1, step: 'review', focus: 'security' },
      ],
      parts: [
        {
          round: 1,
          position: 0,
          title: 'a',
          brief: 'b',
          touches: [],
          state: 'building',
          attempts: 0,
        },
      ],
    });
    const { panel } = await openTeam(team, [
      messageOf(1, 'Found a gap', {
        role: 'reviewer',
        runId: run,
        kind: 'finding',
        toRole: 'builder',
        toSlot: 1,
      }),
      messageOf(2, 'Old news', { createdAt: Date.UTC(2020, 0, 5, 12) }),
    ]);
    const log = await panel.findByRole('log', { name: 'Channel' });
    await within(log).findByText('Found a gap');
    expect(
      within(log).getByText('Reviewing (security)', { selector: 'strong' }),
    ).toBeInTheDocument();
    expect(within(log).getByText('to Builder 2')).toBeInTheDocument();
    expect(within(log).getByText('Finding')).toBeInTheDocument();
    expect(within(log).getByText(/2020/)).toBeInTheDocument();
    expect(
      within(panel.getByRole('list', { name: 'Parts' })).getByText('Building'),
    ).toBeInTheDocument();
    expect(panel.getByRole('textbox', { name: 'Message to the team' })).toHaveAttribute(
      'maxlength',
      '8000',
    );
  });
});

describe('Team chip on the board', () => {
  it('shows the team of a card, red with its reason when it waits', async () => {
    const board = boardServer();
    const daemon = teamRoutes(
      teamOf({
        state: 'held',
        holdReason: 'Budget reached at 100%',
        parts: [
          {
            round: 1,
            position: 0,
            title: 'a',
            brief: 'b',
            touches: [],
            state: 'built',
            attempts: 1,
          },
          {
            round: 1,
            position: 1,
            title: 'c',
            brief: 'd',
            touches: [],
            state: 'waiting',
            attempts: 0,
          },
        ],
      }),
    );
    for (const [route, handler] of Object.entries(daemon.routes)) board.api.set(route, handler);
    renderApp('/board');
    const chip = await screen.findByTitle('Budget reached at 100%');
    expect(chip).toHaveClass('card-team-red');
    expect(chip).toHaveTextContent(`Team${DOT}held${DOT}R1/3`);
  });
});
