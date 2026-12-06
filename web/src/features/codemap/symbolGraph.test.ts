import { describe, expect, it } from 'vitest';
import { dependency, deps, site, symbol } from '../../test/codeMapServer';
import { findSymbol, shortName, symbolGraph } from './symbolGraph';

const asked = symbol({ id: 1, qualifiedName: 'app::build' });
const run = site({ id: 2, qualifiedName: 'app::run', line: 30 });
const helper = site({ id: 3, qualifiedName: 'app::helper', line: 40 });
const leaf = site({ id: 4, qualifiedName: 'app::leaf', line: 50 });

function shape(found: Parameters<typeof symbolGraph>[0]) {
  const graph = symbolGraph(found);
  return {
    nodes: graph.nodes.map((node) => [node.key, node.asked, node.proven]),
    edges: graph.edges.map((edge) => [edge.from, edge.to, edge.kind, edge.look ?? '']),
    layout: graph.layoutEdges.map((edge) => [edge.from, edge.to]),
    outside: graph.outside,
  };
}

describe('symbolGraph', () => {
  it('draws an arrow from the symbol used to its user, by-name ones in a look of their own', () => {
    const graph = shape(
      deps({
        symbol: asked,
        dependencies: [
          // run uses the asked symbol; the asked symbol uses helper by its name alone
          dependency({ from: run, to: asked }),
          dependency({ from: asked, to: helper, resolution: 'by-name', proven: false }),
        ],
      }),
    );

    expect(graph.nodes).toEqual([
      ['1', true, true],
      ['2', false, true],
      ['3', false, false],
    ]);
    expect(graph.edges).toEqual([
      ['1', '2', 'normal', ''],
      ['3', '1', 'normal', 'cm-by-name'],
    ]);
  });

  it('marks a symbol behind a by-name step unproven unless a proven reference reaches it', () => {
    const behind = deps({
      symbol: asked,
      dependencies: [
        dependency({ from: asked, to: helper, resolution: 'by-name', proven: false }),
        dependency({ depth: 2, from: helper, to: leaf, proven: false }),
      ],
    });
    expect(shape(behind).nodes).toContainEqual(['4', false, false]);

    const reached = deps({
      symbol: asked,
      dependencies: [
        ...behind.dependencies,
        dependency({ from: asked, to: run }),
        dependency({ depth: 2, from: run, to: leaf }),
      ],
    });
    expect(shape(reached).nodes).toContainEqual(['4', false, true]);
    expect(shape(reached).nodes).toContainEqual(['3', false, false]);
  });

  it('keeps one arrow per pair, by name only when no reference between them is exact', () => {
    const graph = shape(
      deps({
        symbol: asked,
        dependencies: [
          dependency({ from: asked, to: helper, resolution: 'by-name', proven: false }),
          dependency({ from: asked, to: helper, line: 12 }),
          dependency({ from: asked, to: run, resolution: 'by-name', proven: false }),
          dependency({ from: asked, to: run, line: 13, resolution: 'by-name', proven: false }),
        ],
      }),
    );

    expect(graph.edges).toEqual([
      ['3', '1', 'normal', ''],
      ['2', '1', 'normal', 'cm-by-name'],
    ]);
  });

  it('draws name-only callers as guesses into the asked symbol and counts what leads outside', () => {
    const graph = shape(
      deps({
        symbol: asked,
        dependencies: [
          dependency({ from: asked, to: null, end: 'external', resolution: null }),
          dependency({ from: asked, to: null, end: 'unmatched', resolution: null }),
        ],
        nameOnly: [
          dependency({ from: run, to: null, end: 'name-only', resolution: null, proven: false }),
        ],
      }),
    );

    expect(graph.nodes).toEqual([
      ['1', true, true],
      ['2', false, false],
    ]);
    expect(graph.edges).toEqual([['1', '2', 'normal', 'cm-by-name']]);
    expect(graph.outside).toBe(2);
  });

  it('splits the reference closing a cycle off the layout and skips a call to itself', () => {
    const graph = shape(
      deps({
        symbol: asked,
        dependencies: [
          dependency({ from: asked, to: run }),
          dependency({ depth: 2, from: run, to: helper }),
          dependency({ depth: 3, from: helper, to: asked }),
          dependency({ from: asked, to: asked }),
        ],
      }),
    );

    expect(graph.edges.filter((edge) => edge[2] === 'cycle')).toHaveLength(1);
    expect(graph.edges).toHaveLength(3);
    expect(graph.layout).toHaveLength(2);
  });

  it('walks a long chain without running out of stack', () => {
    const sites = Array.from({ length: 20_000 }, (_, at) =>
      site({ id: at + 2, qualifiedName: `app::f${String(at)}` }),
    );
    const chain = sites.map((each, at) =>
      dependency({ from: at === 0 ? asked : (sites[at - 1] ?? asked), to: each }),
    );
    const graph = symbolGraph(deps({ symbol: asked, dependencies: chain }));

    expect(graph.nodes).toHaveLength(20_001);
    expect(graph.layoutEdges).toHaveLength(20_000);
  });

  it('is empty while no symbol was found', () => {
    expect(symbolGraph(deps({ outcome: 'unknown', symbol: null })).nodes).toEqual([]);
  });
});

describe('shortName', () => {
  it('keeps a short name and the end of a long one', () => {
    expect(shortName('app::build')).toBe('app::build');
    const long = `crate::${'x'.repeat(40)}::run`;
    expect(shortName(long)).toBe(`...${long.slice(-23)}`);
    expect(shortName(long)).toHaveLength(26);
  });

  it('cuts between characters, never inside one of two UTF-16 units', () => {
    const wide = '\u{1D4B3}';
    expect(shortName(wide.repeat(26))).toBe(wide.repeat(26));
    const shown = shortName(`a${wide.repeat(30)}`);
    expect(shown).toBe(`...${wide.repeat(23)}`);
    // with the u flag only a lone half of a pair falls in this class
    expect(/[\uD800-\uDFFF]/u.test(shown)).toBe(false);
  });
});

describe('findSymbol', () => {
  const nodes = symbolGraph(
    deps({
      symbol: asked,
      dependencies: [
        dependency({ from: site({ id: 5, qualifiedName: 'app.models.Card' }), to: asked }),
        dependency({ from: site({ id: 6, qualifiedName: 'app::cards::render' }), to: asked }),
      ],
    }),
  ).nodes;

  it('prefers the whole name, then its last parts, then its start, then any part', () => {
    expect(findSymbol(nodes, 'APP::BUILD')).toBe('1');
    expect(findSymbol(nodes, 'card')).toBe('5');
    expect(findSymbol(nodes, 'cards::render')).toBe('6');
    expect(findSymbol(nodes, 'app.mod')).toBe('5');
    expect(findSymbol(nodes, 'rend')).toBe('6');
  });

  it('finds nothing for an empty or unknown text', () => {
    expect(findSymbol(nodes, ' ')).toBeNull();
    expect(findSymbol(nodes, 'nowhere')).toBeNull();
  });
});
