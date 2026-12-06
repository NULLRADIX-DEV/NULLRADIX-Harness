import { describe, expect, it } from 'vitest';
import { isStep, readCodeRoute, writeCodeRoute } from './route';

describe('readCodeRoute', () => {
  it('reads every field of the code view from the address', () => {
    const route = readCodeRoute(
      new URLSearchParams(
        'view=code&repo=arches&ct=outline&cq=run&cp=src%2Fa&cs=src%2Fa.rs%3A4&ci=17&cv=graph',
      ),
    );
    expect(route).toEqual({
      repository: 'arches',
      tab: 'outline',
      query: 'run',
      path: 'src/a',
      symbol: 'src/a.rs:4',
      pick: '17',
      references: 'graph',
    });
  });

  it('reads no pick from an id that is no positive number', () => {
    for (const id of ['0', '-3', 'x', '1.5', '9'.repeat(16)]) {
      expect(readCodeRoute(new URLSearchParams(`ci=${id}`)).pick).toBe('');
    }
  });

  it('falls back to the map for a missing or unknown tab and keeps the others', () => {
    expect(readCodeRoute(new URLSearchParams()).tab).toBe('map');
    expect(readCodeRoute(new URLSearchParams('ct=nope')).tab).toBe('map');
    for (const tab of ['modules', 'search', 'outline', 'map']) {
      expect(readCodeRoute(new URLSearchParams(`ct=${tab}`)).tab).toBe(tab);
    }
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

  it('drops the pick of the symbol before when another symbol is set', () => {
    const before = new URLSearchParams('cs=src%2Fa.rs%3A2&ci=4');
    expect(writeCodeRoute(before, { symbol: 'src/b.rs:9' }).has('ci')).toBe(false);
    expect(writeCodeRoute(before, { symbol: 'src/b.rs:9', pick: '7' }).get('ci')).toBe('7');
    expect(writeCodeRoute(before, { query: 'run' }).get('ci')).toBe('4');
  });

  it('drops an empty field and the first tab', () => {
    const next = writeCodeRoute(new URLSearchParams('cq=run&ct=search'), {
      query: '',
      tab: 'map',
    });
    expect(next.has('cq')).toBe(false);
    expect(next.has('ct')).toBe(false);
  });

  it('drops the list of references, which is the view an address without one shows', () => {
    const graph = writeCodeRoute(new URLSearchParams(), { references: 'graph' });
    expect(graph.get('cv')).toBe('graph');
    expect(writeCodeRoute(graph, { references: 'list' }).has('cv')).toBe(false);
    // only the view drops the word; a search for it stays
    expect(writeCodeRoute(graph, { query: 'list' }).get('cq')).toBe('list');
    expect(readCodeRoute(new URLSearchParams('cv=nope')).references).toBe('list');
  });

  it('writes the folders as a tab of its own now that the map comes first', () => {
    expect(writeCodeRoute(new URLSearchParams(), { tab: 'modules' }).get('ct')).toBe('modules');
  });
});

describe('isStep', () => {
  it('counts choosing a folder or a symbol as a step and a repository switch as none', () => {
    expect(isStep({ path: 'src' })).toBe(true);
    expect(isStep({ symbol: 'src/a.rs:4', pick: '3' })).toBe(true);
    expect(isStep({ tab: 'outline', path: 'src' })).toBe(true);
    expect(isStep({ query: 'run' })).toBe(false);
    expect(isStep({ tab: 'search' })).toBe(false);
    expect(isStep({ repository: 'bridges', path: '', symbol: '', query: '' })).toBe(false);
  });
});
