import { describe, expect, it } from 'vitest';
import {
  filterParams,
  monthStart,
  parseFilter,
  rangeProblem,
  reportParams,
  spanDays,
  withEdge,
  withPeriod,
} from './range';

const TODAY = '2026-12-08';

function parse(query: string) {
  return parseFilter(new URLSearchParams(query), TODAY);
}

describe('parseFilter', () => {
  it('defaults to this month grouped by project', () => {
    expect(parse('')).toEqual({
      period: 'month',
      from: '2026-12-01',
      to: TODAY,
      by: 'project',
      ticket: null,
    });
  });

  it('recognizes the presets by their days', () => {
    expect(parse(`from=${TODAY}&to=${TODAY}`).period).toBe('today');
    expect(parse(`from=2026-11-09&to=${TODAY}`).period).toBe('last30');
    expect(parse(`from=2026-12-01&to=${TODAY}`).period).toBe('month');
    expect(parse('from=2026-10-01&to=2026-10-31').period).toBe('custom');
  });

  it('fills a missing edge like the daemon does', () => {
    expect(parse('from=2026-12-03')).toMatchObject({ from: '2026-12-03', to: TODAY });
    expect(parse('to=2026-11-15')).toMatchObject({ from: '2026-11-01', to: '2026-11-15' });
  });

  it('drops days that are not dates, grouping and tickets it does not know', () => {
    expect(parse('from=2026-02-30&to=soon&by=day&ticket=arc 1')).toMatchObject({
      period: 'month',
      by: 'project',
      ticket: null,
    });
  });

  it('keeps a turned range for the form to refuse', () => {
    const filter = parse('from=2026-12-05&to=2026-12-01');
    expect(filter.period).toBe('custom');
    expect(rangeProblem(filter)).toBe('From must not be after To.');
  });

  it('keeps a custom range that equals a preset custom when the address says so', () => {
    expect(parse(`from=2026-12-01&to=${TODAY}&range=custom`).period).toBe('custom');
    expect(parse('range=custom').period).toBe('month');
  });

  it('reads a ticket and shows its whole history without a range', () => {
    expect(parse('ticket=arc-0007&by=model')).toMatchObject({
      period: 'all',
      ticket: 'ARC-0007',
      by: 'model',
    });
    expect(parse('ticket=ARC-0007&from=2026-12-01&to=2026-12-08').period).toBe('month');
  });
});

describe('filterParams', () => {
  it('leaves the defaults out', () => {
    expect(filterParams(parse('')).toString()).toBe('');
  });

  it('writes a preset as its days and the grouping when it is not the default', () => {
    const filter = withPeriod(parse('by=ticket'), 'last30', TODAY);
    expect(filterParams(filter).toString()).toBe('from=2026-11-09&to=2026-12-08&by=ticket');
  });

  it('marks a custom range so it survives a reload', () => {
    const filter = withPeriod(parse(''), 'custom', TODAY);
    const written = filterParams(filter);
    expect(written.toString()).toBe('from=2026-12-01&to=2026-12-08&range=custom');
    expect(parseFilter(written, TODAY).period).toBe('custom');
  });

  it('keeps the whole history of a ticket out of the range and a month in', () => {
    expect(filterParams(parse('ticket=ARC-0007')).toString()).toBe('ticket=ARC-0007');
    const month = withPeriod(parse('ticket=ARC-0007'), 'month', TODAY);
    expect(filterParams(month).toString()).toBe('from=2026-12-01&to=2026-12-08&ticket=ARC-0007');
  });
});

describe('rangeProblem', () => {
  it('allows 366 days and refuses one more', () => {
    expect(spanDays('2025-12-08', '2026-12-08')).toBe(366);
    expect(rangeProblem(parse('from=2025-12-08&to=2026-12-08'))).toBeNull();
    expect(rangeProblem(parse('from=2025-12-07&to=2026-12-08'))).toBe(
      'A range covers at most 366 days.',
    );
  });

  it('has nothing to refuse in the whole history', () => {
    expect(rangeProblem(parse('ticket=ARC-0007'))).toBeNull();
  });
});

describe('withEdge', () => {
  it('makes the range custom', () => {
    const filter = withEdge(parse(''), 'from', '2026-11-20');
    expect(filter).toMatchObject({ period: 'custom', from: '2026-11-20', to: TODAY });
  });
});

describe('reportParams', () => {
  it('sends the days, and none for the whole history', () => {
    expect(reportParams(parse(''), 'day')).toEqual({
      from: '2026-12-01',
      to: TODAY,
      groupBy: 'day',
      ticketKey: null,
    });
    expect(reportParams(parse('ticket=ARC-0007'), 'model')).toEqual({
      groupBy: 'model',
      ticketKey: 'ARC-0007',
    });
  });

  it('finds the first day of a month', () => {
    expect(monthStart('2026-02-28')).toBe('2026-02-01');
  });
});
