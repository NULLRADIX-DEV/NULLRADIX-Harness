import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { json, problem } from '../../test/fakeApi';
import {
  ENTRY_ID,
  GRAPH,
  OTHER_ID,
  entry,
  graphNode,
  graphOf,
  memoryServer,
} from '../../test/memoryServer';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import { NOT_FOUND } from './MemoryGraph';
import { memoryKeys } from './queries';
import type { MemoryGraph, MemoryGraphEdge, MemoryGraphNode } from './queries';

const THIRD_ID = '0190a0b0-0000-7000-8000-00000000aa03';
const FOURTH_ID = '0190a0b0-0000-7000-8000-00000000aa04';
// the ceiling the performance plan sets for a page
const DOM_LIMIT = 5000;

// jsdom lays nothing out; the stage gets the size of a window
beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('graph-stage') ? new DOMRect(0, 0, 1200, 700) : new DOMRect();
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

function edge(from: string, to: string, kind: MemoryGraphEdge['kind'] = 'link'): MemoryGraphEdge {
  return { from, to, kind };
}

// The rule refers to the proposal and the project fact to the rule; the note stands alone.
function small(): MemoryGraph {
  return graphOf({
    nodes: [
      graphNode({ always: true }),
      graphNode({
        id: OTHER_ID,
        title: 'Keep PRs small',
        kind: 'experience',
        state: 'proposed',
      }),
      graphNode({
        id: THIRD_ID,
        title: 'Ports',
        kind: 'knowledge',
        scope: 'project',
        projectKey: 'ARC',
      }),
      graphNode({ id: FOURTH_ID, title: 'Loose note', kind: 'doc' }),
    ],
    edges: [edge(ENTRY_ID, OTHER_ID, 'link'), edge(THIRD_ID, ENTRY_ID, 'mention')],
    unresolved: 2,
  });
}

function serve(answer: MemoryGraph = small()) {
  return memoryServer({
    [`GET ${GRAPH}`]: () => json(200, answer),
    [`GET /api/v1/memory/${OTHER_ID}`]: () =>
      json(200, entry({ id: OTHER_ID, title: 'Keep PRs small', state: 'proposed' })),
  });
}

function search(router: { state: { location: { search: string } } }): URLSearchParams {
  return new URLSearchParams(router.state.location.search);
}

function asked(api: ReturnType<typeof memoryServer>): URLSearchParams {
  const requests = api.requests(`GET ${GRAPH}`);
  return new URL(requests[requests.length - 1]?.url ?? 'http://localhost/').searchParams;
}

async function openGraph(path = '/memory?view=graph') {
  const app = renderApp(path);
  const svg = await screen.findByRole('group', { name: 'Memory graph' });
  return { ...app, svg };
}

describe('the views of the Memory page', () => {
  it('offers the graph in General and more views in a project', async () => {
    serve();
    const general = renderApp('/memory');
    const views = await screen.findByRole('radiogroup', { name: 'Memory view' });
    expect(
      within(views)
        .getAllByRole('radio')
        .map((radio) => radio.textContent),
    ).toEqual(['Entries', 'Graph', 'Gaps', 'Duplicates', 'Upkeep']);
    general.unmount();

    renderApp('/memory?project=ARC');
    // the code map waits for the project to be known
    await screen.findByRole('radio', { name: 'Code' });
    const inProject = screen.getByRole('radiogroup', { name: 'Memory view' });
    expect(
      within(inProject)
        .getAllByRole('radio')
        .map((radio) => radio.textContent),
    ).toEqual(['Entries', 'Graph', 'Gaps', 'Journal', 'Code', 'Context']);
  });

  it('switches to the graph and back with the address', async () => {
    const api = serve();
    const { router } = renderApp('/memory');

    await userEvent.click(await screen.findByRole('radio', { name: 'Graph' }));

    expect(await screen.findByRole('group', { name: 'Memory graph' })).toBeInTheDocument();
    // the section and the picture have names of their own
    expect(screen.getAllByRole('region', { name: 'Memory entries' })).toHaveLength(1);
    expect(screen.getAllByRole('group', { name: 'Memory graph' })).toHaveLength(1);
    expect(search(router).get('view')).toBe('graph');
    expect(screen.getByRole('radio', { name: 'Graph' })).toHaveAttribute('aria-checked', 'true');
    expect(api.requests(`GET ${GRAPH}`)).toHaveLength(1);
    await userEvent.click(screen.getByRole('radio', { name: 'Entries' }));
    expect(await screen.findByRole('region', { name: 'Memory list' })).toBeInTheDocument();
    expect(search(router).has('view')).toBe(false);
  });

  it('opens on the graph for an address that names it, in General and in a project', async () => {
    serve();
    const general = await openGraph('/memory?view=graph');
    expect(general.svg).toBeInTheDocument();
    general.unmount();

    await openGraph('/memory?project=ARC&view=graph');
    expect(screen.getByRole('radio', { name: 'Graph' })).toHaveAttribute('aria-checked', 'true');
  });

  it('keeps the graph when another area is chosen', async () => {
    serve();
    const { router } = await openGraph('/memory?project=ARC&view=graph');

    const areas = screen.getByRole('navigation', { name: 'Memory areas' });
    await userEvent.click(within(areas).getByRole('button', { name: /General/ }));

    expect(search(router).get('view')).toBe('graph');
    expect(search(router).has('project')).toBe(false);
  });
});

describe('the memory graph', () => {
  it('asks for the area, state, kind and tag of the page and no search words', async () => {
    const api = serve();
    await openGraph('/memory?view=graph&q=words&all=1&kind=rule&tag=Tooling&state=proposed');

    const sent = asked(api);
    expect(sent.get('state')).toBe('proposed');
    expect(sent.get('kind')).toBe('rule');
    expect(sent.get('tag')).toBe('tooling');
    expect(sent.get('scope')).toBe('global');
    expect(sent.has('q')).toBe(false);
    expect(sent.has('limit')).toBe(false);
  });

  it('asks for a project, and for a board of it', async () => {
    const api = serve();
    const project = await openGraph('/memory?view=graph&project=ARC');
    expect(asked(api).get('project')).toBe('ARC');
    expect(asked(api).has('scope')).toBe(false);
    project.unmount();

    await openGraph('/memory?view=graph&project=ARC&board=b1');
    expect(asked(api).get('board')).toBe('b1');
    expect(asked(api).has('project')).toBe(false);
  });

  it('has no search box and no search over every area, but kind, tag and state', async () => {
    serve();
    await openGraph();

    expect(screen.queryByRole('searchbox', { name: 'Search memory' })).not.toBeInTheDocument();
    expect(screen.queryByRole('checkbox', { name: 'All areas' })).not.toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Kind' })).toBeInTheDocument();
    expect(screen.getByRole('searchbox', { name: 'Tag' })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Active' })).toHaveAttribute('aria-selected', 'true');
  });

  it('asks again when a filter or the state changes', async () => {
    const api = serve();
    await openGraph();

    await choose(screen.getByRole('combobox', { name: 'Kind' }), 'Rule');
    await waitFor(() => {
      expect(asked(api).get('kind')).toBe('rule');
    });
    await userEvent.click(screen.getByRole('tab', { name: 'Archived' }));
    await waitFor(() => {
      expect(asked(api).get('state')).toBe('archived');
    });
    expect(asked(api).get('kind')).toBe('rule');
  });

  it('draws a box per entry with its title, kind and area, and counts them', async () => {
    serve();
    const { svg } = await openGraph();

    const rule = within(svg).getByRole('button', { name: 'Use pnpm, Rule, General, always' });
    expect(within(rule).getByText('Use pnpm')).toBeInTheDocument();
    expect(within(rule).getByText('Rule, General')).toBeInTheDocument();
    expect(within(rule).getByText('always')).toBeInTheDocument();
    expect(within(svg).getByRole('button', { name: 'Ports, Knowledge, ARC' })).toBeInTheDocument();
    expect(within(svg).getAllByRole('button')).toHaveLength(4);
    expect(screen.getByText('4 entries')).toBeInTheDocument();
    expect(screen.getByText('2 references')).toBeInTheDocument();
    expect(screen.getByText('1 entry without references')).toBeInTheDocument();
    expect(screen.getByText('2 links without a target')).toBeInTheDocument();
    expect(screen.queryByText(/shown$/)).not.toBeInTheDocument();
    expect(screen.queryByText('Some references left out')).not.toBeInTheDocument();
  });

  it('marks proposed entries dashed and always entries, and colors a box by its kind', async () => {
    serve();
    const { svg } = await openGraph();

    const proposed = within(svg).getByRole('button', { name: /^Keep PRs small,/ });
    expect(proposed).toHaveClass('mem-proposed');
    expect(proposed).toHaveAttribute('data-status', 'experience');
    expect(proposed).not.toHaveClass('mem-always');
    expect(within(proposed).queryByText('always')).not.toBeInTheDocument();
    const rule = within(svg).getByRole('button', { name: /^Use pnpm,/ });
    expect(rule).toHaveClass('mem-always');
    expect(rule).not.toHaveClass('mem-proposed');
    expect(rule).toHaveAttribute('data-status', 'rule');
  });

  it('draws a link solid and a mention dotted, an arrow to the entry referred to', async () => {
    serve();
    const { svg } = await openGraph();

    expect(svg.querySelectorAll('path.graph-edge.is-link')).toHaveLength(1);
    expect(svg.querySelectorAll('path.graph-edge.is-mention')).toHaveLength(1);
    expect(svg.querySelectorAll('path.graph-arrow')).toHaveLength(2);
    // free layout: straight lines, no curves
    for (const line of svg.querySelectorAll('path.graph-edge')) {
      expect(line.getAttribute('d')).toMatch(/^M [\d. -]+ L [\d. -]+$/);
    }
  });

  it('highlights the neighbours of a hovered entry and dims the rest', async () => {
    serve();
    const { svg } = await openGraph();

    const rule = within(svg).getByRole('button', { name: /^Use pnpm,/ });
    await userEvent.hover(rule);

    expect(svg).toHaveClass('has-hover');
    expect(rule).toHaveClass('is-hovered');
    expect(within(svg).getByRole('button', { name: /^Keep PRs small,/ })).toHaveClass(
      'is-neighbor',
    );
    expect(within(svg).getByRole('button', { name: /^Ports,/ })).toHaveClass('is-neighbor');
    expect(within(svg).getByRole('button', { name: /^Loose note,/ })).toHaveClass('is-dimmed');
    expect(svg.querySelectorAll('path.graph-edge.is-upstream')).toHaveLength(1);
    expect(svg.querySelectorAll('path.graph-edge.is-downstream')).toHaveLength(1);
    await userEvent.unhover(rule);
    expect(svg).not.toHaveClass('has-hover');
  });

  it('highlights the neighbours of a focused entry too', async () => {
    serve();
    const { svg } = await openGraph();

    within(svg)
      .getByRole('button', { name: /^Ports,/ })
      .focus();

    await waitFor(() => {
      expect(within(svg).getByRole('button', { name: /^Use pnpm,/ })).toHaveClass('is-neighbor');
    });
    expect(within(svg).getByRole('button', { name: /^Loose note,/ })).toHaveClass('is-dimmed');
  });

  it('opens the entry of a clicked box and of a key press, and frames the open one', async () => {
    serve();
    const { svg, router } = await openGraph();

    await userEvent.click(within(svg).getByRole('button', { name: /^Use pnpm,/ }));

    expect(search(router).get('entry')).toBe(ENTRY_ID);
    expect(search(router).get('view')).toBe('graph');
    expect(await screen.findByRole('article', { name: /Use pnpm/ })).toBeInTheDocument();
    await waitFor(() => {
      expect(within(svg).getByRole('button', { name: /^Use pnpm,/ })).toHaveClass('is-selected');
    });
    expect(within(svg).getByRole('button', { name: /^Ports,/ })).not.toHaveClass('is-selected');

    within(svg)
      .getByRole('button', { name: /^Keep PRs small,/ })
      .focus();
    await userEvent.keyboard('{Enter}');
    expect(search(router).get('entry')).toBe(OTHER_ID);
  });

  it('closes the open entry again and keeps the graph', async () => {
    serve();
    const { svg, router } = await openGraph(`/memory?view=graph&entry=${ENTRY_ID}`);

    await screen.findByRole('article', { name: /Use pnpm/ });
    await userEvent.keyboard('{Escape}');

    await waitFor(() => {
      expect(search(router).has('entry')).toBe(false);
    });
    expect(search(router).get('view')).toBe('graph');
    expect(svg).toBeInTheDocument();
  });

  it('hides the entries without references and still counts them', async () => {
    serve();
    const { svg } = await openGraph();

    await userEvent.click(
      screen.getByRole('checkbox', { name: 'Hide entries without references (1)' }),
    );

    expect(within(svg).getAllByRole('button')).toHaveLength(3);
    expect(within(svg).queryByRole('button', { name: /^Loose note,/ })).not.toBeInTheDocument();
    expect(screen.getByText('1 entry without references')).toBeInTheDocument();
    await userEvent.click(
      screen.getByRole('checkbox', { name: 'Hide entries without references (1)' }),
    );
    expect(within(svg).getAllByRole('button')).toHaveLength(4);
  });

  it('says so when hiding leaves nothing', async () => {
    serve(graphOf({ nodes: [graphNode(), graphNode({ id: OTHER_ID, title: 'Other' })] }));
    await openGraph();

    await userEvent.click(
      screen.getByRole('checkbox', { name: 'Hide entries without references (2)' }),
    );

    expect(await screen.findByText('No entry has a reference.')).toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'Memory graph' })).not.toBeInTheDocument();
    await userEvent.click(
      screen.getByRole('checkbox', { name: 'Hide entries without references (2)' }),
    );
    expect(await screen.findByRole('group', { name: 'Memory graph' })).toBeInTheDocument();
  });

  it('shows the code entries link to as nodes of its own, and hides them on request', async () => {
    serve(
      graphOf({
        code: [
          {
            entry: ENTRY_ID,
            repository: 'arches',
            kind: 'symbol',
            path: 'src/lib.rs',
            symbol: 'arches::alpha',
            missing: false,
            changedAt: 5,
          },
        ],
        codeTruncated: true,
      }),
    );
    const { svg } = await openGraph();

    expect(
      within(svg).getByRole('button', {
        name: 'arches::alpha in src/lib.rs, Symbol, arches, changed',
      }),
    ).toBeInTheDocument();
    expect(screen.getByText('1 code target')).toBeInTheDocument();
    expect(screen.getByText('Some code links left out')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('checkbox', { name: 'Show linked code (1)' }));
    expect(within(svg).queryByRole('button', { name: /^arches::alpha/ })).not.toBeInTheDocument();
  });

  it('opens the code map at the file or the symbol of a clicked code node', async () => {
    serve(
      graphOf({
        code: [
          {
            entry: ENTRY_ID,
            repository: 'arches',
            kind: 'symbol',
            path: 'src/lib.rs',
            symbol: 'arches::alpha',
            missing: false,
          },
          {
            entry: ENTRY_ID,
            repository: 'arches',
            kind: 'file',
            path: 'src/main.rs',
            missing: false,
          },
        ],
      }),
    );
    const { svg, router } = await openGraph('/memory?project=ARC&view=graph&entry=' + ENTRY_ID);

    await userEvent.click(
      within(svg).getByRole('button', { name: /^arches::alpha in src\/lib.rs/ }),
    );
    let params = search(router);
    expect(params.get('view')).toBe('code');
    expect(params.get('project')).toBe('ARC');
    expect(params.get('repo')).toBe('arches');
    expect(params.get('ct')).toBe('outline');
    expect(params.get('cp')).toBe('src/lib.rs');
    expect(params.get('cs')).toBe('arches::alpha');
    expect(params.has('entry')).toBe(false);

    await userEvent.click(await screen.findByRole('radio', { name: 'Graph' }));
    const again = await screen.findByRole('group', { name: 'Memory graph' });
    await userEvent.click(within(again).getByRole('button', { name: /^src\/main.rs, File/ }));
    params = search(router);
    expect(params.get('view')).toBe('code');
    expect(params.get('cp')).toBe('src/main.rs');
    expect(params.has('cs')).toBe(false);
  });

  it('says when more entries matched and when references were left out', async () => {
    serve(graphOf({ truncated: true, edgesTruncated: true }));
    await openGraph();

    expect(screen.getByText('Newest 1 shown')).toBeInTheDocument();
    expect(screen.getByText('Some references left out')).toBeInTheDocument();
    expect(screen.queryByText(/Links to old entries/)).not.toBeInTheDocument();
  });

  it('says apart that the lookup of link targets left old entries out', async () => {
    serve(graphOf({ lookupTruncated: true }));
    await openGraph();

    expect(screen.getByText('Links to old entries may be missing')).toBeInTheDocument();
    expect(screen.queryByText('Some references left out')).not.toBeInTheDocument();
  });

  it('names the singular, and no unresolved links when all have a target', async () => {
    serve(graphOf({ unresolved: 1 }));
    await openGraph();

    expect(screen.getByText('1 entry')).toBeInTheDocument();
    expect(screen.getByText('0 references')).toBeInTheDocument();
    expect(screen.getByText('1 link without a target')).toBeInTheDocument();
  });

  it('zooms with the buttons and toggles the legend', async () => {
    serve();
    await openGraph();

    const value = screen.getByRole('button', { name: 'Zoom to 100 %' });
    const before = value.textContent;
    await userEvent.click(screen.getByRole('button', { name: 'Zoom in' }));
    expect(value.textContent).not.toBe(before);
    const legend = screen.getByRole('group', { name: 'Legend' });
    for (const label of ['Rule', 'Constraint', 'Decision', 'Knowledge', 'Doc', 'Experience']) {
      expect(within(legend).getByText(label)).toBeInTheDocument();
    }
    for (const label of ['Proposed', 'Always', 'Link', 'Mention']) {
      expect(within(legend).getByText(label)).toBeInTheDocument();
    }
    await userEvent.click(screen.getByRole('button', { name: 'Legend' }));
    expect(screen.queryByRole('group', { name: 'Legend' })).not.toBeInTheDocument();
  });

  it('finds an entry by its title, focuses it and says when none matches', async () => {
    serve();
    await openGraph();

    const box = screen.getByRole('searchbox', { name: 'Find an entry' });
    await userEvent.type(box, 'ports{Enter}');
    await waitFor(() => {
      expect(document.activeElement?.getAttribute('data-key')).toBe(THIRD_ID);
    });
    await userEvent.clear(box);
    await userEvent.type(box, 'nowhere{Enter}');
    expect(await screen.findByText(NOT_FOUND)).toBeInTheDocument();
    await userEvent.type(box, 'x');
    expect(screen.queryByText(NOT_FOUND)).not.toBeInTheDocument();
  });

  it('searches the entries on show only', async () => {
    serve();
    await openGraph();

    await userEvent.click(
      screen.getByRole('checkbox', { name: 'Hide entries without references (1)' }),
    );
    await userEvent.type(screen.getByRole('searchbox', { name: 'Find an entry' }), 'loose{Enter}');

    expect(await screen.findByText(NOT_FOUND)).toBeInTheDocument();
  });
});

describe('a graph without entries or with a failure', () => {
  it('says there are no entries, and that a filter hides them', async () => {
    serve(graphOf({ nodes: [] }));
    renderApp('/memory?view=graph');
    expect(await screen.findByText('No active entries.')).toBeInTheDocument();
  });

  it('names the filters when one narrows the graph', async () => {
    serve(graphOf({ nodes: [] }));
    renderApp('/memory?view=graph&kind=rule');
    expect(await screen.findByText('No entries match these filters.')).toBeInTheDocument();
  });

  it('does not count search words as filters', async () => {
    serve(graphOf({ nodes: [] }));
    renderApp('/memory?view=graph&q=words');
    expect(await screen.findByText('No active entries.')).toBeInTheDocument();
  });

  it('shows the problem and reads the graph again on retry', async () => {
    let fail = true;
    const api = memoryServer({
      [`GET ${GRAPH}`]: () =>
        fail ? problem(500, 'internal', 'the store failed') : json(200, small()),
    });
    renderApp('/memory?view=graph');

    expect(await screen.findByText(/Could not load the memory graph/)).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('group', { name: 'Memory graph' })).toBeInTheDocument();
    expect(api.requests(`GET ${GRAPH}`).length).toBeGreaterThanOrEqual(2);
  });
});

describe('a failed refetch', () => {
  it('keeps the graph it has and says so above it', async () => {
    let fail = false;
    memoryServer({
      [`GET ${GRAPH}`]: () =>
        fail ? problem(500, 'internal', 'the store failed') : json(200, small()),
    });
    const { queryClient } = renderApp('/memory?view=graph');
    await screen.findByRole('group', { name: 'Memory graph' });

    fail = true;
    await queryClient.invalidateQueries({ queryKey: memoryKeys.all });

    expect(await screen.findByText(/Could not load the memory graph/)).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'Memory graph' })).toBeInTheDocument();
  });
});

describe('a graph of 500 entries', () => {
  it('stays within the DOM budget and finds an entry by keyboard', async () => {
    const nodes: MemoryGraphNode[] = Array.from({ length: 500 }, (_, at) =>
      graphNode({
        id: `0190a0b0-0000-7000-8000-${String(at + 1000).padStart(12, '0')}`,
        title: `Entry ${String(at)}`,
        kind: 'knowledge',
      }),
    );
    const edges = nodes.flatMap((node, at) => [
      edge(node.id, nodes[(at * 7 + 1) % 500]?.id ?? node.id),
      edge(node.id, nodes[(at * 13 + 5) % 500]?.id ?? node.id, 'mention'),
    ]);
    serve(graphOf({ nodes, edges: edges.filter((each) => each.from !== each.to) }));
    const { svg } = await openGraph();

    await screen.findByText('500 entries');
    await waitFor(() => {
      expect(svg.querySelectorAll('.graph-dot').length).toBeGreaterThan(0);
    });
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
    // fitted, the boxes carry no text
    expect(within(svg).queryAllByRole('button')).toHaveLength(0);

    await userEvent.type(
      screen.getByRole('searchbox', { name: 'Find an entry' }),
      'Entry 321{Enter}',
    );
    await waitFor(() => {
      expect(document.activeElement?.getAttribute('data-key')).toBe(nodes[321]?.id);
    });
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
  });
});
