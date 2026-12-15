import type { CardEstimate, Estimate } from '../features/estimates/queries';

export const ESTIMATE_URL = (key: string) => `/api/v1/tickets/${key}/estimate`;

// A proposed estimate of a planned ticket; tests change what they care about.
export function estimate(overrides: Partial<Estimate> = {}): Estimate {
  return {
    state: 'proposed',
    planHash: '0123456789abcdef',
    minutes: 25,
    proposedLevel: 'medium',
    level: null,
    proposedMode: 'single',
    mode: null,
    reason: 'A local change in two files.',
    split: [],
    similarCount: 7,
    similarMinutes: 40,
    budgetMinutes: 50,
    source: 'model',
    createdAt: 1,
    updatedAt: 1,
    version: 3,
    ...overrides,
  };
}

export function confirmed(overrides: Partial<Estimate> = {}): Estimate {
  return estimate({
    state: 'confirmed',
    level: 'medium',
    mode: 'single',
    confirmedBy: 'Ben',
    confirmedAt: 2,
    ...overrides,
  });
}

export function cardEstimate(overrides: Partial<CardEstimate> = {}): CardEstimate {
  return {
    state: 'confirmed',
    minutes: 25,
    level: 'medium',
    mode: 'single',
    budgetMinutes: 50,
    overBudget: false,
    ...overrides,
  };
}
