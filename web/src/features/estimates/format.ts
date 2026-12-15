import type { BadgeTone } from '../../shared/ui/Badge';
import type { CardEstimate, Estimate, EstimateLevel, EstimateMode } from './queries';

export const MINUTES_MIN = 1;
export const MINUTES_MAX = 480;

export const LEVEL_LABELS: Readonly<Record<EstimateLevel, string>> = {
  light: 'Light',
  medium: 'Medium',
  strong: 'Strong',
};

export const MODE_LABELS: Readonly<Record<EstimateMode, string>> = {
  single: 'Single agent',
  team: 'Team',
};

export const LEVELS: readonly EstimateLevel[] = ['light', 'medium', 'strong'];
export const MODES: readonly EstimateMode[] = ['single', 'team'];

// 25 becomes "25m", 65 becomes "1h 5m".
export function minutesText(minutes: number): string {
  if (minutes < 60) return `${String(minutes)}m`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `${String(hours)}h` : `${String(hours)}h ${String(rest)}m`;
}

export interface Chip {
  label: string;
  tone: BadgeTone;
  title: string;
}

function detail(level: EstimateLevel | null | undefined, budget: number | null | undefined) {
  const parts = [
    level == null ? null : LEVEL_LABELS[level],
    budget == null ? null : `budget ${minutesText(budget)}`,
  ].filter((part): part is string => part !== null);
  return parts.join(', ');
}

// What the card says of an estimate; only a planned ticket shows one that waits for something.
export function chipOf(estimate: CardEstimate | null | undefined, status: string): Chip | null {
  if (estimate == null) return null;
  const planned = status === 'planned';
  switch (estimate.state) {
    case 'running':
      return planned
        ? { label: 'Estimating', tone: 'neutral', title: 'The estimate is running' }
        : null;
    case 'proposed':
      return planned
        ? { label: 'Estimate: confirm', tone: 'waiting', title: 'The estimate waits for you' }
        : null;
    case 'failed':
      return planned
        ? { label: 'Estimate failed', tone: 'waiting', title: 'The estimate could not be made' }
        : null;
    case 'stale':
      return planned
        ? { label: 'Estimate outdated', tone: 'waiting', title: 'The plan changed after it' }
        : null;
    case 'confirmed': {
      const { minutes, actualMinutes, overBudget } = estimate;
      if (minutes == null) return null;
      const title = detail(estimate.level, estimate.budgetMinutes);
      if (actualMinutes != null) {
        return {
          label: `${minutesText(minutes)} / ${minutesText(actualMinutes)}`,
          tone: overBudget ? 'danger' : 'neutral',
          title: overBudget ? `Over the budget. ${title}` : title,
        };
      }
      return { label: `~${minutesText(minutes)}`, tone: overBudget ? 'danger' : 'neutral', title };
    }
  }
}

// "+24%" when the real minutes are above the estimate, "-10%" when below.
export function differenceText(estimated: number, real: number): string {
  const percent = Math.round(((real - estimated) / estimated) * 100);
  return `${percent > 0 ? '+' : ''}${String(percent)}%`;
}

// How the budget came about: the estimate, and the real minutes of similar tickets.
export function budgetText(estimate: Estimate): string | null {
  const { budgetMinutes, minutes, similarCount, similarMinutes } = estimate;
  if (budgetMinutes == null) return null;
  const parts: string[] = [];
  if (minutes != null) parts.push(`${minutesText(minutes)} estimated`);
  if (similarCount != null && similarCount > 0 && similarMinutes != null) {
    const runs =
      similarCount === 1 ? '1 similar ticket' : `${String(similarCount)} similar tickets`;
    parts.push(`${runs}, median ${minutesText(similarMinutes)}`);
  } else if (similarCount === 0) {
    parts.push('no similar tickets yet');
  }
  parts.push(`budget ${minutesText(budgetMinutes)} with the buffer`);
  return parts.join(', ');
}

// Whether a run of this many milliseconds passed the minutes of a budget.
export function passedBudget(budgetMinutes: number, millis: number): boolean {
  return millis > budgetMinutes * 60_000;
}

// A whole number of minutes in the range the daemon takes, else the reason.
export function minutesProblem(text: string): string | null {
  const trimmed = text.trim();
  const value = Number(trimmed);
  if (trimmed !== '' && Number.isInteger(value) && value >= MINUTES_MIN && value <= MINUTES_MAX) {
    return null;
  }
  return `Enter a whole number from ${String(MINUTES_MIN)} to ${String(MINUTES_MAX)}.`;
}
