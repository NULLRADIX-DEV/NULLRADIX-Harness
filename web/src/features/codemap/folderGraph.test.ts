import { describe, expect, it } from 'vitest';
import { drawnEdges, findFolder, shortFolder, widthLook } from './folderGraph';
import { graph, graphNode } from '../../test/codeMapServer';

describe('shortFolder', () => {
  it('keeps a path that fits and names the root', () => {
    expect(shortFolder('src/app')).toBe('src/app');
    expect(shortFolder('.')).toBe('. (root)');
    expect(shortFolder('a'.repeat(26))).toBe('a'.repeat(26));
  });

  it('drops the front segments of a long path and keeps the last ones', () => {
    expect(shortFolder('crates/runner/src/windows/process')).toBe('.../src/windows/process');
    expect(shortFolder('crates/domain/src/code_view_module')).toBe('.../src/code_view_module');
  });

  it('cuts inside a last segment that is longer than the box', () => {
    const long = `src/${'x'.repeat(40)}`;
    const shown = shortFolder(long);
    expect(shown).toBe(`...${'x'.repeat(23)}`);
    expect(shown.length).toBeLessThanOrEqual(26);
  });

  it('counts and cuts characters, never one of two UTF-16 units alone', () => {
    const wide = '\u{1D4B3}';
    expect(shortFolder(`src/${wide.repeat(20)}`)).toBe(`src/${wide.repeat(20)}`);
    const shown = shortFolder(`src/${wide.repeat(40)}`);
    expect(shown).toBe(`...${wide.repeat(23)}`);
    // with the u flag only a lone half of a pair falls in this class
    expect(/[\uD800-\uDFFF]/u.test(shown)).toBe(false);
  });

  it('never exceeds the room of a box', () => {
    for (const folder of [
      'a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p',
      'x'.repeat(200),
      'p/' + 'q'.repeat(24),
    ]) {
      expect(shortFolder(folder).length).toBeLessThanOrEqual(26);
    }
  });
});

describe('widthLook', () => {
  it('grows with each doubling of the references and stops at the fifth look', () => {
    const looks = [1, 2, 3, 4, 7, 8, 15, 16, 1000, 1_000_000].map(widthLook);
    expect(looks).toEqual([
      'is-w1',
      'is-w2',
      'is-w2',
      'is-w3',
      'is-w3',
      'is-w4',
      'is-w4',
      'is-w5',
      'is-w5',
      'is-w5',
    ]);
  });

  it('takes zero references as the first look', () => {
    expect(widthLook(0)).toBe('is-w1');
  });
});

describe('drawnEdges', () => {
  it('marks the references closing a cycle and gives each edge its width', () => {
    const edges = drawnEdges(
      graph({
        edges: [{ from: 'a', to: 'b', references: 4 }],
        cycleEdges: [{ from: 'b', to: 'a', references: 1 }],
      }),
    );
    expect(edges).toEqual([
      { from: 'a', to: 'b', kind: 'normal', look: 'is-w3' },
      { from: 'b', to: 'a', kind: 'cycle', look: 'is-w1' },
    ]);
  });
});

describe('findFolder', () => {
  const nodes = ['crates/app/src', 'crates/api/src', 'web/src/app', 'app'].map((folder) =>
    graphNode({ folder }),
  );

  it('prefers the exact path, then the end of a path, then its start, then any part', () => {
    expect(findFolder(nodes, 'APP')).toBe('app');
    expect(findFolder(nodes, 'src/app')).toBe('web/src/app');
    expect(findFolder(nodes, 'api/src')).toBe('crates/api/src');
    expect(findFolder(nodes, 'crates/api')).toBe('crates/api/src');
    expect(findFolder(nodes, 'rates')).toBe('crates/app/src');
  });

  it('finds nothing for an empty or unknown text', () => {
    expect(findFolder(nodes, ' ')).toBeNull();
    expect(findFolder(nodes, 'nowhere')).toBeNull();
  });
});
