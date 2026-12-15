import { describe, expect, it } from 'vitest';
import { cardEstimate, estimate } from '../../test/estimateFixture';
import { budgetText, chipOf, differenceText, minutesProblem, minutesText } from './format';

describe('minutesText', () => {
  it.each([
    [5, '5m'],
    [59, '59m'],
    [60, '1h'],
    [65, '1h 5m'],
    [480, '8h'],
  ])('writes %i minutes as %s', (minutes, text) => {
    expect(minutesText(minutes)).toBe(text);
  });
});

describe('chipOf', () => {
  it('says estimating while the run is under way', () => {
    expect(chipOf(cardEstimate({ state: 'running', minutes: null }), 'planned')?.label).toBe(
      'Estimating',
    );
  });

  it('asks for the confirmation of a proposal', () => {
    const chip = chipOf(cardEstimate({ state: 'proposed' }), 'planned');
    expect(chip).toMatchObject({ label: 'Estimate: confirm', tone: 'waiting' });
  });

  it('shows the confirmed minutes before the run', () => {
    const chip = chipOf(cardEstimate(), 'planned');
    expect(chip).toMatchObject({ label: '~25m', tone: 'neutral' });
    expect(chip?.title).toBe('Medium, budget 50m');
  });

  it('puts the real minutes next to the estimate after the run', () => {
    const chip = chipOf(cardEstimate({ actualMinutes: 31 }), 'done');
    expect(chip).toMatchObject({ label: '25m / 31m', tone: 'neutral' });
  });

  it('turns red once the build passed its budget', () => {
    const chip = chipOf(cardEstimate({ actualMinutes: 61, overBudget: true }), 'in-progress');
    expect(chip).toMatchObject({ label: '25m / 1h 1m', tone: 'danger' });
    expect(chip?.title).toMatch(/^Over the budget/);
  });

  it('flags a failed and an outdated estimate of a planned ticket', () => {
    expect(chipOf(cardEstimate({ state: 'failed', minutes: null }), 'planned')?.label).toBe(
      'Estimate failed',
    );
    expect(chipOf(cardEstimate({ state: 'stale' }), 'planned')?.label).toBe('Estimate outdated');
  });

  it('keeps quiet about a waiting estimate once the ticket left Planned', () => {
    for (const state of ['running', 'proposed', 'failed', 'stale'] as const) {
      expect(chipOf(cardEstimate({ state }), 'in-progress')).toBeNull();
    }
  });

  it('has no chip for a ticket without an estimate', () => {
    expect(chipOf(null, 'planned')).toBeNull();
    expect(chipOf(undefined, 'planned')).toBeNull();
  });
});

describe('the numbers of an estimate', () => {
  it('shows the difference to the real minutes in percent', () => {
    expect(differenceText(25, 31)).toBe('+24%');
    expect(differenceText(40, 36)).toBe('-10%');
    expect(differenceText(30, 30)).toBe('0%');
  });

  it('explains the budget with the similar tickets', () => {
    expect(budgetText(estimate())).toBe(
      '25m estimated, 7 similar tickets, median 40m, budget 50m with the buffer',
    );
    expect(budgetText(estimate({ similarCount: 0, similarMinutes: null }))).toBe(
      '25m estimated, no similar tickets yet, budget 50m with the buffer',
    );
    expect(budgetText(estimate({ budgetMinutes: null }))).toBeNull();
  });

  it('takes whole minutes from 1 to 480', () => {
    expect(minutesProblem('25')).toBeNull();
    expect(minutesProblem(' 480 ')).toBeNull();
    for (const bad of ['', '0', '481', '2.5', 'abc']) {
      expect(minutesProblem(bad)).toBe('Enter a whole number from 1 to 480.');
    }
  });
});
