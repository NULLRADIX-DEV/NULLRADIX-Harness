import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { boardServer } from '../../test/boardServer';
import {
  ACCOUNT_MAIN,
  DAY_END,
  PROJECT_ARC,
  arcBudget,
  budget,
  budgetId,
  budgetServer,
  standing,
} from '../../test/budgetsFixture';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import { budgetKeys, type Budget } from './budgetQueries';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 11, 8, 12));
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// The costs page over a daemon holding these budgets; `tweak` changes the routes before it loads.
function setup(seed: Budget[], tweak?: (api: ReturnType<typeof boardServer>['api']) => void) {
  const { api } = boardServer();
  const server = budgetServer(api, seed);
  tweak?.(api);
  const view = renderApp('/costs');
  return { api, server, ...view };
}

async function rows(): Promise<HTMLElement[]> {
  const list = await screen.findByRole('list', { name: 'Budgets' });
  return within(list).queryAllByRole('listitem');
}

async function dialog(name: string | RegExp): Promise<HTMLElement> {
  return screen.findByRole('dialog', { name });
}

// A question about something lost for good is an alert dialog.
async function confirmation(name: string): Promise<HTMLElement> {
  return screen.findByRole('alertdialog', { name });
}

const WARNING = standing({ percent: 84, state: 'warning', spentUsd: 33.6, spentTokens: 1_500_000 });
const REACHED = standing({ percent: 120, state: 'reached', spentUsd: 12, spentTokens: 0 });

describe('BudgetsPanel list', () => {
  it('shows a row per budget with scope, period, spent of limit, meter, state and period end', async () => {
    setup([
      budget(1),
      arcBudget(2, {
        limitUsd: 40,
        limitTokens: 2_000_000,
        standing: { ...WARNING, periodEndsAt: new Date(2027, 0, 1).getTime() },
      }),
      budget(3, {
        scope: 'account',
        accountId: ACCOUNT_MAIN,
        accountName: 'Main account',
        standing: REACHED,
      }),
      budget(4, {
        period: 'month',
        releasedUntil: DAY_END,
        standing: standing({ state: 'released', percent: 130, spentUsd: 13 }),
      }),
    ]);
    const [all, project, account, released] = await rows().then(async (found) => {
      await waitFor(() => {
        expect(found).toHaveLength(4);
      });
      return found;
    });
    const row = (item: HTMLElement | undefined) => {
      if (item === undefined) throw new Error('missing row');
      return within(item);
    };

    expect(row(all).getByText('All runs')).toBeInTheDocument();
    expect(row(all).getByText('Today')).toBeInTheDocument();
    expect(row(all).getByText('OK')).toBeInTheDocument();
    expect(row(all).getByText('$2.00 of $10.00')).toBeInTheDocument();
    expect(row(all).getByText('Resets 9 Dec 00:00')).toBeInTheDocument();

    expect(row(project).getByText('ARC - Arches')).toBeInTheDocument();
    expect(row(project).getByText('This month')).toBeInTheDocument();
    expect(row(project).getByText('80 % reached')).toBeInTheDocument();
    expect(row(project).getByText('$33.60 of $40.00')).toBeInTheDocument();
    expect(row(project).getByText('1.5M of 2M tokens')).toBeInTheDocument();
    expect(row(project).getByText('Resets 1 Jan 00:00')).toBeInTheDocument();

    expect(row(account).getByText('Main account')).toBeInTheDocument();
    expect(row(account).getByText('Reached')).toBeInTheDocument();
    const bar = row(account).getByRole('progressbar');
    expect(bar).toHaveAttribute('aria-valuenow', '100');
    expect(bar).toHaveAttribute('aria-valuetext', '120 %');
    expect(row(account).getByText('120 %')).toBeInTheDocument();

    expect(row(released).getByText('Released until 9 Dec 00:00')).toBeInTheDocument();
  });

  it('says there are no budgets', async () => {
    setup([]);
    expect(await screen.findByText('No budgets')).toBeInTheDocument();
  });

  it('shows a failure with a retry', async () => {
    let fail = true;
    setup([], (api) => {
      api.set('GET /api/v1/budgets', () =>
        fail ? problem(500, 'internal', 'broke') : json(200, { items: [] }),
      );
    });
    expect(await screen.findByText('Could not load the budgets.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('No budgets')).toBeInTheDocument();
  });
});

describe('BudgetsPanel create', () => {
  async function open() {
    await userEvent.click(await screen.findByRole('button', { name: 'Add budget' }));
    return dialog('Add budget');
  }

  it('sends the body of the form and shows the new row', async () => {
    const { server } = setup([arcBudget(1)]);
    await rows();
    const form = await open();
    await userEvent.type(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' }), '12.5');
    await userEvent.click(within(form).getByRole('button', { name: 'Add budget' }));
    await waitFor(() => {
      expect(server.calls.created).toEqual([{ scope: 'all', period: 'day', limitUsd: 12.5 }]);
    });
    await waitFor(async () => {
      expect(await rows()).toHaveLength(2);
    });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('sends the project and the period of a project budget', async () => {
    const { server } = setup([]);
    const form = await open();
    const submit = within(form).getByRole('button', { name: 'Add budget' });
    await choose(within(form).getByRole('combobox', { name: 'Counts' }), 'Project');
    await userEvent.type(within(form).getByRole('textbox', { name: 'Token limit' }), '2,000,000');
    expect(submit).toBeDisabled();
    await choose(within(form).getByRole('combobox', { name: 'Project' }), 'ARC - Arches');
    await choose(within(form).getByRole('combobox', { name: 'Period' }), 'Month');
    await userEvent.click(submit);
    await waitFor(() => {
      expect(server.calls.created).toEqual([
        { scope: 'project', period: 'month', projectId: PROJECT_ARC, limitTokens: 2_000_000 },
      ]);
    });
  });

  it('sends the account of an account budget with both limits', async () => {
    const { server } = setup([]);
    const form = await open();
    await choose(within(form).getByRole('combobox', { name: 'Counts' }), 'Account');
    await choose(within(form).getByRole('combobox', { name: 'Account' }), 'Main account');
    await userEvent.type(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' }), '5');
    await userEvent.type(within(form).getByRole('textbox', { name: 'Token limit' }), '900');
    await userEvent.click(within(form).getByRole('button', { name: 'Add budget' }));
    await waitFor(() => {
      expect(server.calls.created).toEqual([
        {
          scope: 'account',
          period: 'day',
          accountId: ACCOUNT_MAIN,
          limitUsd: 5,
          limitTokens: 900,
        },
      ]);
    });
  });

  it('refuses a budget without a limit before sending', async () => {
    const { server } = setup([]);
    const form = await open();
    const submit = within(form).getByRole('button', { name: 'Add budget' });
    expect(submit).toBeDisabled();
    const dollars = within(form).getByRole('textbox', { name: 'Dollar limit (USD)' });
    await userEvent.type(dollars, '4');
    expect(submit).toBeEnabled();
    await userEvent.clear(dollars);
    expect(submit).toBeDisabled();
    await userEvent.type(dollars, '{Enter}');
    expect(server.calls.created).toEqual([]);
  });

  it('refuses a limit that is not a number before sending', async () => {
    const { server } = setup([]);
    const form = await open();
    await userEvent.type(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' }), 'abc');
    await userEvent.type(within(form).getByRole('textbox', { name: 'Token limit' }), '1.5');
    expect(
      within(form).getByText('Enter an amount in dollars, such as 12.50.'),
    ).toBeInTheDocument();
    expect(within(form).getByText('Enter a whole number of tokens.')).toBeInTheDocument();
    expect(within(form).getByRole('button', { name: 'Add budget' })).toBeDisabled();
    expect(server.calls.created).toEqual([]);
  });

  it('puts a field problem of the daemon at its field', async () => {
    const { api } = setup([]);
    api.set('POST /api/v1/budgets', () =>
      problem(422, 'budget-invalid', 'the dollar limit is too small', [
        { field: 'limitUsd', message: 'use 0.01 or more' },
      ]),
    );
    const form = await open();
    const dollars = within(form).getByRole('textbox', { name: 'Dollar limit (USD)' });
    await userEvent.type(dollars, '0.001');
    await userEvent.click(within(form).getByRole('button', { name: 'Add budget' }));
    const message = await within(form).findByText('use 0.01 or more');
    expect(dollars).toHaveAttribute('aria-invalid', 'true');
    expect(dollars).toHaveAttribute('aria-describedby', message.id);
    expect(within(form).getByRole('textbox', { name: 'Token limit' })).not.toHaveAttribute(
      'aria-invalid',
    );
    expect(within(form).queryByText('the dollar limit is too small')).not.toBeInTheDocument();
  });

  it('shows a problem without a field in the form', async () => {
    const { api } = setup([]);
    api.set('POST /api/v1/budgets', () =>
      problem(409, 'budget-duplicate', 'there is already a day budget for all runs'),
    );
    const form = await open();
    await userEvent.type(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' }), '4');
    await userEvent.click(within(form).getByRole('button', { name: 'Add budget' }));
    expect(
      await within(form).findByText('there is already a day budget for all runs'),
    ).toBeInTheDocument();
    expect(form).toBeInTheDocument();
  });

  it('asks before typed input is dropped', async () => {
    setup([]);
    const form = await open();
    await userEvent.type(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' }), '4');
    await userEvent.click(within(form).getByRole('button', { name: 'Cancel' }));
    expect(await screen.findByRole('alertdialog', { name: 'Discard input' })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' })).toHaveValue('4');
    await userEvent.click(within(form).getByRole('button', { name: 'Cancel' }));
    await userEvent.click(screen.getByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('closes an untouched form without asking', async () => {
    setup([]);
    const form = await open();
    await userEvent.click(within(form).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });
});

describe('BudgetsPanel edit', () => {
  const FULL = budget(1, { limitUsd: 10, limitTokens: 1000 });

  async function open(): Promise<HTMLElement> {
    await userEvent.click(
      await screen.findByRole('button', { name: 'Edit the day budget of all runs' }),
    );
    return dialog('Edit day budget of all runs');
  }

  it('sends null for an emptied field and the version, and leaves the other out', async () => {
    const { server } = setup([FULL]);
    const form = await open();
    const save = within(form).getByRole('button', { name: 'Save' });
    expect(save).toBeDisabled();
    expect(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' })).toHaveValue('10.00');
    await userEvent.clear(within(form).getByRole('textbox', { name: 'Token limit' }));
    await userEvent.click(save);
    await waitFor(() => {
      expect(server.calls.updated).toEqual([{ id: FULL.id, version: 1, limitTokens: null }]);
    });
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
  });

  it('sends a changed dollar limit alone', async () => {
    const { server } = setup([FULL]);
    const form = await open();
    const dollars = within(form).getByRole('textbox', { name: 'Dollar limit (USD)' });
    await userEvent.clear(dollars);
    await userEvent.type(dollars, '15');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(server.calls.updated).toEqual([{ id: FULL.id, version: 1, limitUsd: 15 }]);
    });
  });

  it('does not let both limits go', async () => {
    const { server } = setup([budget(1, { limitUsd: 10, limitTokens: null })]);
    const form = await open();
    await userEvent.clear(within(form).getByRole('textbox', { name: 'Dollar limit (USD)' }));
    expect(within(form).getByRole('button', { name: 'Save' })).toBeDisabled();
    expect(server.calls.updated).toEqual([]);
  });

  it('puts a field problem of the daemon at its field', async () => {
    const { api } = setup([FULL]);
    api.set(`PATCH /api/v1/budgets/${FULL.id}`, () =>
      problem(422, 'budget-invalid', 'bad', [{ field: 'limitTokens', message: 'too many tokens' }]),
    );
    const form = await open();
    const tokens = within(form).getByRole('textbox', { name: 'Token limit' });
    await userEvent.type(tokens, '0');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    const message = await within(form).findByText('too many tokens');
    expect(tokens).toHaveAttribute('aria-describedby', message.id);
  });

  it('offers the newer budget when the version is stale and can keep the change', async () => {
    const { api, server, queryClient } = setup([FULL]);
    const form = await open();
    server.changeElsewhere(FULL.id, { limitUsd: 20 });
    const dollars = within(form).getByRole('textbox', { name: 'Dollar limit (USD)' });
    await userEvent.clear(dollars);
    await userEvent.type(dollars, '15');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    const choice = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    expect(within(choice).getByText('This budget changed in the meantime.')).toBeInTheDocument();
    await queryClient.invalidateQueries({ queryKey: budgetKeys.all });
    const keep = within(choice).getByRole('button', { name: 'Keep mine' });
    await waitFor(() => {
      expect(keep).toBeEnabled();
    });
    await userEvent.click(keep);
    await waitFor(() => {
      expect(server.calls.updated).toEqual([
        { id: FULL.id, version: 1, limitUsd: 15 },
        { id: FULL.id, version: 2, limitUsd: 15 },
      ]);
    });
    expect(api.requests(`PATCH /api/v1/budgets/${FULL.id}`)).toHaveLength(2);
  });

  it('loads the newer budget into the form', async () => {
    const { server, queryClient } = setup([FULL]);
    const form = await open();
    server.changeElsewhere(FULL.id, { limitUsd: 20 });
    const dollars = within(form).getByRole('textbox', { name: 'Dollar limit (USD)' });
    await userEvent.type(dollars, '1');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    const choice = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    await queryClient.invalidateQueries({ queryKey: budgetKeys.all });
    await userEvent.click(within(choice).getByRole('button', { name: 'Load current' }));
    await waitFor(() => {
      expect(dollars).toHaveValue('20.00');
    });
    expect(screen.queryByRole('alertdialog', { name: 'Save conflict' })).not.toBeInTheDocument();
  });

  it('says so when the budget is gone', async () => {
    const { server, queryClient } = setup([FULL]);
    const form = await open();
    server.items().length = 0;
    await queryClient.invalidateQueries({ queryKey: budgetKeys.all });
    expect(await within(form).findByText('This budget no longer exists.')).toBeInTheDocument();
    await userEvent.type(within(form).getByRole('textbox', { name: 'Token limit' }), '1');
    expect(within(form).getByRole('button', { name: 'Save' })).toBeDisabled();
  });
});

describe('BudgetsPanel release', () => {
  it('offers Release only for a reached budget', async () => {
    setup([
      budget(1),
      budget(2, { period: 'month', standing: WARNING }),
      budget(3, { standing: REACHED }),
      budget(4, { period: 'month', standing: standing({ state: 'released', percent: 101 }) }),
    ]);
    await waitFor(async () => {
      expect(await rows()).toHaveLength(4);
    });
    const buttons = screen.getAllByRole('button', { name: /^Release the/ });
    expect(buttons).toHaveLength(1);
    expect(buttons[0]).toHaveAccessibleName('Release the day budget of all runs');
  });

  it('confirms with the end of the day and sends the version', async () => {
    const { server } = setup([budget(3, { standing: REACHED, version: 4 })]);
    await userEvent.click(await screen.findByRole('button', { name: /^Release the/ }));
    const form = await dialog('Release day budget of all runs');
    expect(
      within(form).getByText('Runs start again until the end of this day.'),
    ).toBeInTheDocument();
    expect(server.calls.released).toEqual([]);
    await userEvent.click(within(form).getByRole('button', { name: 'Release' }));
    await waitFor(() => {
      expect(server.calls.released).toEqual([{ id: budgetId(3), version: 4 }]);
    });
    expect(await screen.findByText('Released until 9 Dec 00:00')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Release the/ })).not.toBeInTheDocument();
  });

  it('says the end of the month for a month budget', async () => {
    setup([budget(3, { period: 'month', standing: REACHED })]);
    await userEvent.click(await screen.findByRole('button', { name: /^Release the/ }));
    const form = await dialog('Release month budget of all runs');
    expect(
      within(form).getByText('Runs start again until the end of this month.'),
    ).toBeInTheDocument();
  });

  it('shows the message of a budget that is not at its limit any more', async () => {
    const { api } = setup([budget(3, { standing: REACHED })]);
    api.set(`POST /api/v1/budgets/${budgetId(3)}/release`, () =>
      problem(409, 'budget-not-reached', 'nothing to release'),
    );
    await userEvent.click(await screen.findByRole('button', { name: /^Release the/ }));
    const form = await dialog('Release day budget of all runs');
    await userEvent.click(within(form).getByRole('button', { name: 'Release' }));
    expect(
      await within(form).findByText('This budget is not at its limit any more.'),
    ).toBeInTheDocument();
  });

  it('shows the message of a refused person check', async () => {
    const { api } = setup([budget(3, { standing: REACHED })]);
    api.set(`POST /api/v1/budgets/${budgetId(3)}/release`, () =>
      problem(403, 'budget-needs-person', 'budgets stay with the person'),
    );
    await userEvent.click(await screen.findByRole('button', { name: /^Release the/ }));
    const form = await dialog('Release day budget of all runs');
    await userEvent.click(within(form).getByRole('button', { name: 'Release' }));
    expect(await within(form).findByText('budgets stay with the person')).toBeInTheDocument();
  });

  it('offers the newer budget on a stale version', async () => {
    const { server } = setup([budget(3, { standing: REACHED })]);
    await userEvent.click(await screen.findByRole('button', { name: /^Release the/ }));
    const form = await dialog('Release day budget of all runs');
    server.changeElsewhere(budgetId(3), {});
    await userEvent.click(within(form).getByRole('button', { name: 'Release' }));
    const choice = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    expect(within(choice).queryByRole('button', { name: 'Keep mine' })).not.toBeInTheDocument();
    await userEvent.click(within(choice).getByRole('button', { name: 'Load current' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });
});

describe('BudgetsPanel delete', () => {
  it('confirms and sends the version', async () => {
    const { server } = setup([budget(1, { version: 3 })]);
    await userEvent.click(
      await screen.findByRole('button', { name: 'Delete the day budget of all runs' }),
    );
    const form = await confirmation('Delete day budget of all runs');
    expect(server.calls.deleted).toEqual([]);
    await userEvent.click(within(form).getByRole('button', { name: 'Delete' }));
    await waitFor(() => {
      expect(server.calls.deleted).toEqual([{ id: budgetId(1), version: 3 }]);
    });
    expect(await screen.findByText('No budgets')).toBeInTheDocument();
  });

  it('keeps the budget when the question is cancelled', async () => {
    const { server } = setup([budget(1)]);
    await userEvent.click(
      await screen.findByRole('button', { name: 'Delete the day budget of all runs' }),
    );
    const form = await confirmation('Delete day budget of all runs');
    await userEvent.click(within(form).getByRole('button', { name: 'Cancel' }));
    expect(server.calls.deleted).toEqual([]);
    expect(await rows()).toHaveLength(1);
  });

  it('offers the newer budget on a stale version', async () => {
    const { server } = setup([budget(1)]);
    await userEvent.click(
      await screen.findByRole('button', { name: 'Delete the day budget of all runs' }),
    );
    const form = await confirmation('Delete day budget of all runs');
    server.changeElsewhere(budgetId(1), { limitUsd: 11 });
    await userEvent.click(within(form).getByRole('button', { name: 'Delete' }));
    expect(await screen.findByRole('alertdialog', { name: 'Save conflict' })).toBeInTheDocument();
    expect(server.items()).toHaveLength(1);
  });

  it('shows the message of a refused person check', async () => {
    const { api } = setup([budget(1)]);
    api.set(`DELETE /api/v1/budgets/${budgetId(1)}`, () =>
      problem(403, 'budget-needs-person', 'budgets stay with the person'),
    );
    await userEvent.click(
      await screen.findByRole('button', { name: 'Delete the day budget of all runs' }),
    );
    const form = await confirmation('Delete day budget of all runs');
    await userEvent.click(within(form).getByRole('button', { name: 'Delete' }));
    expect(await within(form).findByText('budgets stay with the person')).toBeInTheDocument();
  });
});
