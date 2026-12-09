import { formatCost, formatDay, isoDay } from '../dashboard/format';
import { formatTokens } from '../runs/format';
import type { Budget, BudgetPeriod } from './budgetQueries';

export const PERIOD_NAME: Record<BudgetPeriod, string> = { day: 'Day', month: 'Month' };
export const PERIOD_WHEN: Record<BudgetPeriod, string> = { day: 'Today', month: 'This month' };
const PERIOD_UNIT: Record<BudgetPeriod, string> = { day: 'day', month: 'month' };

// "all runs", the project key or the account name.
export function scopeName(budget: Budget): string {
  if (budget.scope === 'project') return budget.projectKey ?? 'a deleted project';
  if (budget.scope === 'account') return budget.accountName ?? 'a deleted account';
  return 'all runs';
}

// The scope as the list shows it, with the project name.
export function scopeTitle(budget: Budget): string {
  if (budget.scope === 'project') {
    const key = budget.projectKey ?? 'Deleted project';
    return budget.projectName ? `${key} - ${budget.projectName}` : key;
  }
  if (budget.scope === 'account') return budget.accountName ?? 'Deleted account';
  return 'All runs';
}

// Spent of the limit, one text per set limit.
export function spentOf(budget: Budget): string[] {
  const { spentUsd, spentTokens } = budget.standing;
  const texts: string[] = [];
  if (budget.limitUsd != null) {
    texts.push(`${formatCost(spentUsd)} of ${formatCost(budget.limitUsd)}`);
  }
  if (budget.limitTokens != null) {
    texts.push(`${formatTokens(spentTokens)} of ${formatTokens(budget.limitTokens)} tokens`);
  }
  return texts;
}

// "10 Dec 00:00" in the time of this browser.
export function formatMoment(ms: number): string {
  const date = new Date(ms);
  const time = `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
  return `${formatDay(isoDay(date))} ${time}`;
}

export function runsStartAgain(period: BudgetPeriod): string {
  return `Runs start again until the end of this ${PERIOD_UNIT[period]}.`;
}

// One line of the banner: "Day budget of ARC at 84 %".
export function bannerLine(budget: Budget): string {
  const { percent, state } = budget.standing;
  const head = `${PERIOD_NAME[budget.period]} budget of ${scopeName(budget)}`;
  return state === 'reached'
    ? `${head} reached (${String(percent)} %)`
    : `${head} at ${String(percent)} %`;
}
