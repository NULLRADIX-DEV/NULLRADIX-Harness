import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent, type UserEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { renderApp } from '../../test/renderApp';
import { KEY, messageOf, teamOf, teamRoutes } from '../../test/teamBoardServer';
import { DOT } from './labels';
import type { Team } from './queries';

let user: UserEvent;

beforeEach(() => {
  user = userEvent.setup({ delay: null });
});

async function openTeam(team: Team, messages = [messageOf(1, 'Part one is built')]) {
  const board = boardServer();
  const daemon = teamRoutes(team, messages);
  for (const [route, handler] of Object.entries(daemon.routes)) board.api.set(route, handler);
  renderApp('/board');
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await user.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
  await user.click(await panel.findByRole('tab', { name: 'Team' }));
  return { panel, daemon, board };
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
    await panel.findByRole('list', { name: /Channel|Members/ }).catch(() => null);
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
