import { describe, expect, it } from 'vitest';
import {
  areaOf,
  drawnReferences,
  entryLabel,
  findEntry,
  shortTitle,
  shownGraph,
  type GraphEntryNode,
} from './graph';
import type { MemoryGraph, MemoryGraphNode } from './queries';

function node(id: string, overrides: Partial<MemoryGraphNode> = {}): MemoryGraphNode {
  return {
    id,
    title: `Entry ${id}`,
    kind: 'knowledge',
    scope: 'global',
    state: 'active',
    always: false,
    tags: [],
    ...overrides,
  };
}

function graph(nodes: MemoryGraphNode[], edges: MemoryGraph['edges'] = []): MemoryGraph {
  return {
    nodes,
    edges,
    unresolved: 0,
    truncated: false,
    edgesTruncated: false,
    lookupTruncated: false,
  };
}

describe('shownGraph', () => {
  const nodes = [node('a'), node('b'), node('c'), node('d')];
  const edges: MemoryGraph['edges'] = [{ from: 'a', to: 'b', kind: 'link' }];

  it('shows every entry and counts those without a reference', () => {
    const shown = shownGraph(graph(nodes, edges), false);
    expect(shown.nodes.map((entry) => entry.key)).toEqual(['a', 'b', 'c', 'd']);
    expect(shown.loose).toBe(2);
  });

  it('hides the entries without a reference in either direction and still counts them', () => {
    const shown = shownGraph(graph(nodes, edges), true);
    expect(shown.nodes.map((entry) => entry.key)).toEqual(['a', 'b']);
    expect(shown.loose).toBe(2);
  });

  it('hides everything of a graph without a reference', () => {
    const shown = shownGraph(graph(nodes), true);
    expect(shown.nodes).toEqual([]);
    expect(shown.loose).toBe(4);
  });
});

describe('drawnReferences', () => {
  it('draws a link solid and a mention dotted, from the one that refers', () => {
    const drawn = drawnReferences(
      graph(
        [],
        [
          { from: 'a', to: 'b', kind: 'link' },
          { from: 'b', to: 'c', kind: 'mention' },
        ],
      ),
    );
    expect(drawn).toEqual([
      { from: 'a', to: 'b', kind: 'normal', look: 'is-link' },
      { from: 'b', to: 'c', kind: 'normal', look: 'is-mention' },
    ]);
  });
});

describe('entry text', () => {
  it('cuts a long title with dots and keeps a short one', () => {
    expect(shortTitle('Short')).toBe('Short');
    expect(shortTitle('x'.repeat(26))).toBe('x'.repeat(26));
    expect(shortTitle('y'.repeat(27))).toBe(`${'y'.repeat(23)}...`);
  });

  it('never splits an emoji when it cuts', () => {
    const cut = shortTitle('\u{1F600}'.repeat(30));
    expect(cut).toBe(`${'\u{1F600}'.repeat(23)}...`);
  });

  it('names the area of an entry', () => {
    expect(areaOf(node('a'))).toBe('General');
    expect(areaOf(node('a', { scope: 'project', projectKey: 'ARC' }))).toBe('ARC');
    expect(areaOf(node('a', { scope: 'board', projectKey: 'ARC' }))).toBe('ARC board');
    expect(areaOf(node('a', { scope: 'project' }))).toBe('Project');
  });

  it('describes an entry for a screen reader, without the state of an active one', () => {
    expect(entryLabel(node('a', { title: 'Use pnpm', kind: 'rule' }))).toBe(
      'Use pnpm, Rule, General',
    );
    expect(
      entryLabel(node('a', { title: 'Use pnpm', kind: 'rule', always: true, state: 'proposed' })),
    ).toBe('Use pnpm, Rule, General, always, proposed');
  });
});

describe('findEntry', () => {
  const entries: GraphEntryNode[] = [
    { ...node('a', { title: 'Release notes' }), key: 'a' },
    { ...node('b', { title: 'Notes' }), key: 'b' },
    { ...node('c', { title: 'Plan the release' }), key: 'c' },
  ];

  it('prefers the whole title, then the end of one, then the start, then any part', () => {
    expect(findEntry(entries, 'notes')).toBe('b');
    expect(findEntry(entries, 'release')).toBe('c');
    expect(findEntry(entries, 'plan')).toBe('c');
    expect(findEntry(entries, 'lease')).toBe('a');
  });

  it('finds nothing for an empty or unknown search', () => {
    expect(findEntry(entries, '  ')).toBeNull();
    expect(findEntry(entries, 'nothing')).toBeNull();
  });
});
