import { describe, expect, it } from 'vitest';
import { NO_FILTER, isFiltering, readFilter, writeFilter } from './filter';

describe('memory filter in the address', () => {
  it('defaults to General and the active entries', () => {
    expect(readFilter(new URLSearchParams(''))).toEqual(NO_FILTER);
  });

  it('reads every filter and ignores unknown values', () => {
    const read = readFilter(
      new URLSearchParams('q=pnpm&state=proposed&kind=rule&tag=ci&project=ARC&board=b1'),
    );
    expect(read).toEqual({
      q: 'pnpm',
      state: 'proposed',
      kind: 'rule',
      project: 'ARC',
      board: 'b1',
      tag: 'ci',
      agents: false,
      all: false,
      sort: '',
    });
    expect(readFilter(new URLSearchParams('state=gone&kind=nonsense'))).toEqual(NO_FILTER);
  });

  it('ignores a board without a project', () => {
    expect(readFilter(new URLSearchParams('board=b1')).board).toBe('');
  });

  it('writes the filters and keeps the other parameters', () => {
    const written = writeFilter(new URLSearchParams('entry=e1&kind=doc&project=OLD'), {
      q: 'a b',
      state: 'archived',
      kind: '',
      project: 'ARC',
      board: 'b1',
      tag: 'ci',
      agents: false,
      all: false,
      sort: 'least',
    });
    expect(written.get('sort')).toBe('least');
    expect(written.get('entry')).toBe('e1');
    expect(written.get('q')).toBe('a b');
    expect(written.get('state')).toBe('archived');
    expect(written.get('project')).toBe('ARC');
    expect(written.get('board')).toBe('b1');
    expect(written.has('kind')).toBe(false);
    expect(writeFilter(new URLSearchParams('state=proposed'), NO_FILTER).toString()).toBe('');
  });

  it('drops the board with the project', () => {
    const written = writeFilter(new URLSearchParams(), { ...NO_FILTER, board: 'b1' });
    expect(written.toString()).toBe('');
  });

  it('round-trips all=1 and reads anything else as off', () => {
    expect(readFilter(new URLSearchParams('all=1')).all).toBe(true);
    expect(readFilter(new URLSearchParams('all=0')).all).toBe(false);
    expect(readFilter(new URLSearchParams('all=yes')).all).toBe(false);
    const written = writeFilter(new URLSearchParams('entry=e1'), { ...NO_FILTER, all: true });
    expect(written.get('all')).toBe('1');
    expect(written.get('entry')).toBe('e1');
    expect(writeFilter(written, NO_FILTER).has('all')).toBe(false);
  });

  it('round-trips agents=1 and reads anything else as off', () => {
    expect(readFilter(new URLSearchParams('agents=1')).agents).toBe(true);
    expect(readFilter(new URLSearchParams('agents=yes')).agents).toBe(false);
    const written = writeFilter(new URLSearchParams('entry=e1'), { ...NO_FILTER, agents: true });
    expect(written.get('agents')).toBe('1');
    expect(written.get('entry')).toBe('e1');
    expect(writeFilter(written, NO_FILTER).has('agents')).toBe(false);
  });

  it('round-trips the sort and reads an unknown one as the default', () => {
    expect(readFilter(new URLSearchParams('sort=unused')).sort).toBe('unused');
    expect(readFilter(new URLSearchParams('sort=least')).sort).toBe('least');
    expect(readFilter(new URLSearchParams('sort=newest')).sort).toBe('');
    const written = writeFilter(new URLSearchParams('entry=e1'), { ...NO_FILTER, sort: 'unused' });
    expect(written.get('sort')).toBe('unused');
    expect(written.get('entry')).toBe('e1');
    expect(writeFilter(written, NO_FILTER).has('sort')).toBe(false);
  });

  it('counts anything but the area and the state as filtering', () => {
    expect(isFiltering({ ...NO_FILTER, state: 'proposed', project: 'ARC' })).toBe(false);
    expect(isFiltering({ ...NO_FILTER, q: ' ' })).toBe(false);
    expect(isFiltering({ ...NO_FILTER, tag: 'ci' })).toBe(true);
    expect(isFiltering({ ...NO_FILTER, agents: true })).toBe(true);
    expect(isFiltering({ ...NO_FILTER, project: 'ARC', board: 'b1' })).toBe(true);
  });
});
