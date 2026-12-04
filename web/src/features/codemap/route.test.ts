import { describe, expect, it } from 'vitest';
import { clearCodeRoute, readCodeRoute, writeCodeRoute } from './route';

describe('readCodeRoute', () => {
  it('reads every field of the code view from the address', () => {
    const route = readCodeRoute(
      new URLSearchParams('view=code&repo=arches&ct=outline&cq=run&cp=src%2Fa&cs=src%2Fa.rs%3A4'),
    );
    expect(route).toEqual({
      repository: 'arches',
      tab: 'outline',
      query: 'run',
      path: 'src/a',
      symbol: 'src/a.rs:4',
    });
  });

  it('falls back to the folders for a missing or unknown tab', () => {
    expect(readCodeRoute(new URLSearchParams()).tab).toBe('modules');
    expect(readCodeRoute(new URLSearchParams('ct=nope')).tab).toBe('modules');
  });
});

describe('writeCodeRoute', () => {
  it('sets a field and leaves the other parameters alone', () => {
    const next = writeCodeRoute(new URLSearchParams('project=ARC&view=code'), {
      symbol: 'src/a.rs:4',
    });
    expect(next.get('project')).toBe('ARC');
    expect(next.get('cs')).toBe('src/a.rs:4');
  });

  it('drops an empty field and the first tab', () => {
    const next = writeCodeRoute(new URLSearchParams('cq=run&ct=search'), {
      query: '',
      tab: 'modules',
    });
    expect(next.has('cq')).toBe(false);
    expect(next.has('ct')).toBe(false);
  });
});

describe('clearCodeRoute', () => {
  it('removes the code parameters only', () => {
    const next = clearCodeRoute(new URLSearchParams('project=ARC&view=code&repo=a&cs=x:1'));
    expect(next.toString()).toBe('project=ARC');
  });
});
