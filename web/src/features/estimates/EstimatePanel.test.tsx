import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { ESTIMATE_URL, cardEstimate, confirmed, estimate } from '../../test/estimateFixture';
import { FakeEventSource } from '../../test/eventSource';
import { json, problem } from '../../test/fakeApi';
import { knownValueRoutes } from '../../test/knownValues';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import type { Estimate } from './queries';

const KEY = 'ARC-0001';
const CONFIRM = `POST ${ESTIMATE_URL(KEY)}/confirm`;
const SPLIT = `POST ${ESTIMATE_URL(KEY)}/split`;
const RUNS = `POST /api/v1/tickets/${KEY}/estimate-runs`;

const PARTS = [
  { title: 'Add the login form', description: 'Fields and layout', acceptance: '- [ ] shown' },
  { title: 'Check the password', description: 'Server side', acceptance: '- [ ] checked' },
];

function setup(current: Estimate | null, change: Parameters<typeof ticket>[0] = {}) {
  const planned = ticket({ status: 'planned', column: 'planned', plan: 'Do it', ...change });
  const fake = boardServer({ entries: [entry(planned)] });
  for (const [route, handler] of Object.entries(knownValueRoutes())) fake.api.set(route, handler);
  const state = { estimate: current };
  fake.api.set(`GET ${ESTIMATE_URL(KEY)}`, () =>
    state.estimate === null
      ? problem(404, 'estimate-not-found', 'no estimate')
      : json(200, state.estimate),
  );
  return { ...fake, state };
}

async function openPanel(column = 'Planned') {
  const region = await screen.findByRole('region', { name: column });
  await userEvent.click(await within(region).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  return within(panel);
}

async function section() {
  const panel = await openPanel();
  return within(await panel.findByRole('region', { name: 'Estimate' }));
}

function bodyOf(request: Request | undefined): Promise<unknown> {
  if (request === undefined) throw new Error('no request was sent');
  return request.clone().json();
}

describe('the estimate section of the ticket panel', () => {
  it('shows what the model made of the plan', async () => {
    setup(estimate({ split: PARTS }));
    renderApp('/board');

    const estimateSection = await section();
    expect(await estimateSection.findByText('Proposed, waits for confirmation')).toBeVisible();
    expect(estimateSection.getByText('25m')).toBeVisible();
    expect(estimateSection.getByText('Medium')).toBeVisible();
    expect(estimateSection.getByText('Single agent')).toBeVisible();
    expect(estimateSection.getByText('A local change in two files.')).toBeVisible();
    expect(
      estimateSection.getByText(
        '25m estimated, 7 similar tickets, median 40m, budget 50m with the buffer',
      ),
    ).toBeVisible();
    expect(estimateSection.getByText('Check the password')).toBeVisible();
  });

  it('confirms the proposal as it is', async () => {
    const { api, state } = setup(estimate());
    api.set(CONFIRM, () => {
      state.estimate = confirmed({ version: 4 });
      return json(200, state.estimate);
    });
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Confirm' }));

    expect(await estimateSection.findByText('Confirmed')).toBeVisible();
    expect(await bodyOf(api.requests(CONFIRM)[0])).toEqual({ version: 3 });
  });

  it('recommends a team for a team estimate', async () => {
    setup(estimate({ proposedMode: 'team' }));
    renderApp('/board');

    expect(await (await section()).findByText('Team recommended')).toBeVisible();
  });

  it('sends only what the person changed', async () => {
    const { api, state } = setup(estimate());
    api.set(CONFIRM, () => {
      state.estimate = confirmed({ version: 4, minutes: 40 });
      return json(200, state.estimate);
    });
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Change' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    const minutes = dialog.getByRole('textbox', { name: 'Minutes' });
    await userEvent.clear(minutes);
    await userEvent.type(minutes, '40');
    await choose(dialog.getByRole('combobox', { name: 'Level' }), 'Strong');
    await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));

    await waitFor(() => {
      expect(api.requests(CONFIRM)).toHaveLength(1);
    });
    expect(await bodyOf(api.requests(CONFIRM)[0])).toEqual({
      version: 3,
      minutes: 40,
      level: 'strong',
    });
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Estimate of ${KEY}` })).toBeNull();
    });
  });

  it('shows a refused field under the field that caused it', async () => {
    const { api } = setup(estimate());
    api.set(CONFIRM, () =>
      problem(422, 'estimate-invalid', 'the estimate is not valid', [
        { field: 'minutes', message: 'minutes are 1 to 480, not 600' },
      ]),
    );
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Change' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    const minutes = dialog.getByRole('textbox', { name: 'Minutes' });
    await userEvent.clear(minutes);
    await userEvent.type(minutes, '30');
    await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));

    const message = await dialog.findByText('minutes are 1 to 480, not 600');
    expect(minutes).toHaveAttribute('aria-invalid', 'true');
    expect(minutes).toHaveAccessibleDescription('minutes are 1 to 480, not 600');
    expect(message.closest('label')).toBeNull();
  });

  it('shows the refusal of a field the person did not touch at that field', async () => {
    const { api } = setup(estimate({ state: 'failed', minutes: null, proposedLevel: null }));
    api.set(CONFIRM, () =>
      problem(422, 'estimate-invalid', 'give the mode of the estimate', [
        { field: 'mode', message: 'give the mode of the estimate' },
      ]),
    );
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Set by hand' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Minutes' }), '30');
    await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));

    const message = await dialog.findByText('give the mode of the estimate');
    expect(message).toHaveClass('field-error');
    expect(dialog.getByRole('combobox', { name: 'Mode' })).toHaveAccessibleDescription(
      'give the mode of the estimate',
    );
  });

  it('refuses minutes outside 1 to 480 before it asks the daemon', async () => {
    const { api } = setup(estimate());
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Change' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    const minutes = dialog.getByRole('textbox', { name: 'Minutes' });
    await userEvent.clear(minutes);
    await userEvent.type(minutes, '600');
    await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));

    expect(await dialog.findByText('Enter a whole number from 1 to 480.')).toBeVisible();
    expect(minutes).toHaveAttribute('aria-invalid', 'true');
    expect(api.requests(CONFIRM)).toHaveLength(0);
  });

  it('starts an estimate for a plan without one', async () => {
    const { api, state } = setup(null);
    api.set(RUNS, () => {
      state.estimate = estimate({ state: 'running', minutes: null, proposedLevel: null });
      return json(202, state.estimate);
    });
    renderApp('/board');

    const estimateSection = await section();
    expect(await estimateSection.findByText('No estimate yet.')).toBeVisible();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Estimate' }));

    expect(await estimateSection.findByRole('button', { name: 'Estimating...' })).toBeDisabled();
    expect(api.requests(RUNS)).toHaveLength(1);
  });

  it('says why an estimate could not start', async () => {
    const { api } = setup(null);
    api.set(RUNS, () => problem(409, 'estimate-running', 'running'));
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Estimate' }));

    expect(
      await estimateSection.findByText('An estimate of this ticket is running already.'),
    ).toBeVisible();
  });

  it('has no section for a ticket without a plan or an estimate', async () => {
    setup(null, { plan: '' });
    renderApp('/board');

    const panel = await openPanel();
    expect(panel.queryByRole('region', { name: 'Estimate' })).toBeNull();
  });

  it('reads the estimate again when the ticket changes', async () => {
    const { api, state } = setup(estimate());
    renderApp('/board');

    const estimateSection = await section();
    await estimateSection.findByText('Proposed, waits for confirmation');
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    state.estimate = confirmed({ version: 4 });
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 9, entity: 'ticket', entityId: KEY, op: 'update', at: 2 },
        '9',
      );
    });

    expect(await estimateSection.findByText('Confirmed')).toBeVisible();
    expect(api.requests(`GET ${ESTIMATE_URL(KEY)}`).length).toBeGreaterThan(1);
  });
});

describe('the states a change can start from', () => {
  it('sends the new version when the person retries after a conflict', async () => {
    const { api, state } = setup(estimate());
    let calls = 0;
    api.set(CONFIRM, () => {
      calls += 1;
      if (calls > 1) {
        state.estimate = confirmed({ version: 5 });
        return json(200, state.estimate);
      }
      // somebody else changed the estimate meanwhile
      state.estimate = estimate({ version: 4, minutes: 30 });
      return problem(409, 'version-conflict', 'stale');
    });
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Change' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));
    expect(await dialog.findByText(/changed in the meantime/)).toBeVisible();
    await waitFor(() => {
      expect(dialog.getByRole('textbox', { name: 'Minutes' })).toHaveValue('30');
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));

    await waitFor(() => {
      expect(api.requests(CONFIRM)).toHaveLength(2);
    });
    expect(await bodyOf(api.requests(CONFIRM)[0])).toEqual({ version: 3 });
    expect(await bodyOf(api.requests(CONFIRM)[1])).toEqual({ version: 4 });
  });

  it('offers neither a change nor a split for an outdated estimate', async () => {
    setup(estimate({ state: 'stale', split: PARTS }));
    renderApp('/board');

    const estimateSection = await section();
    expect(await estimateSection.findByRole('button', { name: 'Estimate again' })).toBeEnabled();
    expect(estimateSection.queryByRole('button', { name: 'Change' })).toBeNull();
    expect(estimateSection.queryByRole('button', { name: 'Set by hand' })).toBeNull();
    expect(estimateSection.queryByRole('button', { name: 'Split' })).toBeNull();
  });

  it('asks before a confirmed estimate is replaced', async () => {
    const { api } = setup(confirmed());
    api.set(RUNS, () => json(202, estimate({ state: 'running', minutes: null })));
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Estimate again' }));
    expect(api.requests(RUNS)).toHaveLength(0);
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Keep it' }));
    expect(api.requests(RUNS)).toHaveLength(0);

    await userEvent.click(estimateSection.getByRole('button', { name: 'Estimate again' }));
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Replace it' }));
    await waitFor(() => {
      expect(api.requests(RUNS)).toHaveLength(1);
    });
  });

  it('shows only the error of the last action', async () => {
    const { api } = setup(estimate());
    api.set(CONFIRM, () => problem(409, 'estimate-not-ready', 'not ready'));
    api.set(RUNS, () => problem(409, 'estimate-running', 'running'));
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Confirm' }));
    expect(await estimateSection.findByText(/not ready/)).toBeVisible();
    await userEvent.click(estimateSection.getByRole('button', { name: 'Estimate again' }));
    expect(
      await estimateSection.findByText('An estimate of this ticket is running already.'),
    ).toBeVisible();
    expect(estimateSection.queryByText(/The estimate is not ready/)).toBeNull();
  });
});

describe('the split of an estimate', () => {
  it('opens the review of the ticket drafts with the parts', async () => {
    setup(estimate({ split: PARTS }));
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Split' }));

    const dialog = within(await screen.findByRole('dialog', { name: `Split ${KEY}` }));
    expect(await dialog.findByText('Review the tickets')).toBeVisible();
    expect(dialog.getByDisplayValue('Add the login form')).toBeVisible();
    expect(dialog.getByText('Check the password')).toBeVisible();
    expect(dialog.getByDisplayValue('Fields and layout')).toBeVisible();
    expect(dialog.queryByRole('button', { name: 'Try again' })).toBeNull();
    expect(dialog.getByRole('button', { name: 'Split into 2 tickets' })).toBeEnabled();
  });

  it('splits the ticket into the reviewed parts', async () => {
    const { api } = setup(estimate({ split: PARTS }));
    api.set(SPLIT, async (request) => {
      const body = (await request.json()) as { drafts: { title: string }[] };
      return json(201, {
        items: body.drafts.map((draft, at) =>
          ticket({ number: at + 2, key: `ARC-000${String(at + 2)}`, title: draft.title }),
        ),
      });
    });
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Split' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Split ${KEY}` }));
    const title = await dialog.findByDisplayValue('Add the login form');
    await userEvent.clear(title);
    await userEvent.type(title, 'Add the form');
    await userEvent.click(dialog.getByRole('button', { name: 'Split into 2 tickets' }));

    await waitFor(() => {
      expect(api.requests(SPLIT)).toHaveLength(1);
    });
    const sent = (await bodyOf(api.requests(SPLIT)[0])) as {
      version: number;
      drafts: { title: string; description: string; acceptance: string }[];
    };
    expect(sent.version).toBe(3);
    expect(sent.drafts.map((draft) => draft.title)).toEqual(['Add the form', 'Check the password']);
    expect(sent.drafts[1]).toMatchObject({
      description: 'Server side',
      acceptance: '- [ ] checked',
    });
    expect(
      await screen.findByText(/Split ARC-0001 into 2 tickets: ARC-0002, ARC-0003/),
    ).toBeVisible();
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Split ${KEY}` })).toBeNull();
    });
  });

  it('marks the part a duplicate title came from', async () => {
    const { api } = setup(estimate({ split: PARTS }));
    api.set(SPLIT, () =>
      problem(409, 'ticket-duplicate', 'part 2 has the title of ARC-0007', [
        { field: 'drafts.1.title', message: 'an open ticket has this title' },
      ]),
    );
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Split' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Split ${KEY}` }));
    await userEvent.click(await dialog.findByRole('button', { name: 'Split into 2 tickets' }));

    expect(await dialog.findByText('an open ticket has this title')).toBeVisible();
  });

  it('keeps the dialog when the estimate changed meanwhile', async () => {
    const { api } = setup(estimate({ split: PARTS }));
    api.set(SPLIT, () => problem(409, 'version-conflict', 'the estimate changed'));
    renderApp('/board');

    const estimateSection = await section();
    await userEvent.click(await estimateSection.findByRole('button', { name: 'Split' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Split ${KEY}` }));
    await userEvent.click(await dialog.findByRole('button', { name: 'Split into 2 tickets' }));

    expect(await dialog.findByText(/The estimate changed in the meantime/)).toBeVisible();
    expect(dialog.getByDisplayValue('Add the login form')).toBeVisible();
  });

  it('offers no split without parts', async () => {
    setup(estimate());
    renderApp('/board');

    const estimateSection = await section();
    await estimateSection.findByText('Proposed, waits for confirmation');
    expect(estimateSection.queryByRole('button', { name: 'Split' })).toBeNull();
  });
});

describe('the estimate chip on a card', () => {
  async function withChip(
    state: Parameters<typeof cardEstimate>[0],
    current: Estimate,
    change: Parameters<typeof ticket>[0] = {},
    column = 'Planned',
  ) {
    const fake = setup(current, change);
    const cards = fake.api.get('GET /api/v1/cards');
    if (cards === undefined) throw new Error('no cards route');
    fake.api.set('GET /api/v1/cards', async (request) => {
      const body = (await (await cards(request)).json()) as { items: object[] };
      return json(200, {
        items: body.items.map((card) => ({ ...card, estimate: cardEstimate(state) })),
      });
    });
    renderApp('/board');
    const region = await screen.findByRole('region', { name: column });
    return { ...fake, region: within(region) };
  }

  it('opens the confirmation from the chip without opening the ticket', async () => {
    const { api, state, region } = await withChip({ state: 'proposed' }, estimate());
    api.set(CONFIRM, () => {
      state.estimate = confirmed({ version: 4 });
      return json(200, state.estimate);
    });

    await userEvent.click(await region.findByRole('button', { name: 'Estimate: confirm' }));

    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).toBeNull();
    await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));
    await waitFor(() => {
      expect(api.requests(CONFIRM)).toHaveLength(1);
    });
  });

  it('shows the confirmed minutes and, over the budget, the red chip', async () => {
    const { region } = await withChip(
      { actualMinutes: 61, overBudget: true },
      confirmed({ actualMinutes: 61 }),
    );

    const chip = await region.findByRole('button', { name: /^Estimate 25m \/ 1h 1m/ });
    expect(chip).toHaveTextContent('25m / 1h 1m');
    expect(chip).toHaveClass('danger');
  });

  it('asks the daemon for no estimate while the board only shows chips', async () => {
    const { api, region } = await withChip({ state: 'proposed' }, estimate());
    await region.findByRole('button', { name: 'Estimate: confirm' });
    expect(api.requests(`GET ${ESTIMATE_URL(KEY)}`)).toHaveLength(0);
  });

  it('follows the estimate when it settles while the dialog is open', async () => {
    const { api, state, region } = await withChip(
      { state: 'running', minutes: null },
      estimate({ state: 'running', minutes: null, proposedLevel: null }),
    );
    await userEvent.click(await region.findByRole('button', { name: 'Estimating' }));
    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    expect(await dialog.findByRole('button', { name: 'Confirm' })).toBeDisabled();

    state.estimate = estimate({ version: 4 });
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 9, entity: 'ticket', entityId: KEY, op: 'update', at: 2 },
        '9',
      );
    });

    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Confirm' })).toBeEnabled();
    });
    expect(dialog.getByRole('textbox', { name: 'Minutes' })).toHaveValue('25');
    expect(api.requests(CONFIRM)).toHaveLength(0);
  });

  it('only shows the estimate of a ticket that is no longer planned', async () => {
    const { region } = await withChip(
      {},
      confirmed(),
      { status: 'in-progress', column: 'in-progress' },
      'In progress',
    );

    await userEvent.click(await region.findByRole('button', { name: /^Estimate ~25m/ }));

    const dialog = within(await screen.findByRole('dialog', { name: `Estimate of ${KEY}` }));
    expect(
      await dialog.findByText(/Estimate again and Split are in the ticket panel/),
    ).toBeVisible();
    expect(dialog.getByRole('button', { name: 'Confirm' })).toBeDisabled();
    expect(dialog.getByRole('textbox', { name: 'Minutes' })).toBeDisabled();
  });
});
