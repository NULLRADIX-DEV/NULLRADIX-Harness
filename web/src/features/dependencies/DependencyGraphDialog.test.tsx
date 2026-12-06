import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, PROJECT_ID, boardServer } from '../../test/boardServer';
import { json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { FakeResizeObserver } from '../../test/resizeObserver';
import { EMPTY_GRAPH, NOT_FOUND } from './DependencyGraphDialog';
import type { DependencyGraph, GraphNode } from './queries';

const GRAPH = `/api/v1/projects/${PROJECT_ID}/dependency-graph`;
// the ceiling the performance plan sets for the board
const DOM_LIMIT = 5000;

function node(number: number, overrides: Partial<GraphNode> = {}): GraphNode {
  return {
    key: `ARC-${String(number).padStart(4, '0')}`,
    title: `Ticket ${String(number)}`,
    status: 'planned',
    column: 'planned',
    boardId: BOARD_ID,
    boardName: 'Main',
    spec: null,
    stepsDone: 0,
    stepsTotal: 0,
    external: false,
    ...overrides,
  };
}

function graph(overrides: Partial<DependencyGraph> = {}): DependencyGraph {
  return {
    nodes: [
      node(1),
      node(2, { stepsDone: 1, stepsTotal: 3 }),
      node(3, { external: true, boardName: 'Side' }),
    ],
    edges: [
      { from: 'ARC-0001', to: 'ARC-0002' },
      { from: 'ARC-0002', to: 'ARC-0003' },
    ],
    criticalPath: ['ARC-0001', 'ARC-0002'],
    cycleEdges: [],
    hiddenWithoutEdges: 1,
    hiddenDone: 0,
    ...overrides,
  };
}

// Chains of 40 tickets with steps, 2000 in all.
function large(): DependencyGraph {
  const nodes = Array.from({ length: 2000 }, (_, index) =>
    node(index + 1, { stepsDone: 1, stepsTotal: 3 }),
  );
  const edges = nodes.flatMap((each, index) =>
    index % 40 === 0 ? [] : [{ from: nodes[index - 1]?.key ?? '', to: each.key }],
  );
  return graph({ nodes, edges, criticalPath: [], hiddenWithoutEdges: 0 });
}

function serve(answer: DependencyGraph) {
  const server = boardServer();
  server.api.set(`GET ${GRAPH}`, () => json(200, answer));
  return server;
}

async function openGraph() {
  renderApp('/board');
  await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(screen.getByRole('button', { name: 'Dependencies' }));
  return screen.findByRole('dialog', { name: 'Dependencies' });
}

// jsdom lays nothing out; the stage gets the size of a window
let stageSize = { w: 1200, h: 700 };

beforeEach(() => {
  stageSize = { w: 1200, h: 700 };
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    const stage = this.classList.contains('graph-stage');
    return stage ? new DOMRect(0, 0, stageSize.w, stageSize.h) : new DOMRect();
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('DependencyGraphDialog', () => {
  it('shows the board graph without finished tickets and its counts', async () => {
    const { api } = serve(graph());
    const dialog = await openGraph();
    expect(await within(dialog).findByText('3 tickets')).toBeInTheDocument();
    expect(within(dialog).getByText(/Critical path: 2 open/)).toBeInTheDocument();
    expect(within(dialog).getByText('1 without dependencies hidden')).toBeInTheDocument();
    const asked = new URL(api.requests(`GET ${GRAPH}`)[0]?.url ?? '').searchParams;
    expect(asked.get('boardId')).toBe(BOARD_ID);
    expect(asked.get('includeDone')).toBe('false');
    expect(
      within(dialog).getByRole('button', {
        name: 'ARC-0002 Ticket 2, Planned, critical path, 1 of 3 steps done',
      }),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByRole('button', { name: 'ARC-0003 Ticket 3, Planned, board Side' }),
    ).toBeInTheDocument();

    await userEvent.click(within(dialog).getByRole('switch', { name: 'Finished' }));
    await waitFor(() => {
      const last = api.requests(`GET ${GRAPH}`).at(-1);
      expect(new URL(last?.url ?? '').searchParams.get('includeDone')).toBe('true');
    });
  });

  it('draws the edges of the critical path in their own look', async () => {
    serve(graph());
    const dialog = await openGraph();
    await within(dialog).findByText('3 tickets');
    const svg = within(dialog).getByRole('group', { name: 'Dependency graph' });
    const critical = svg.querySelector('path.graph-edge.is-critical');
    // one critical link, ARC-0001 to ARC-0002, and one plain link beside it
    expect(critical?.getAttribute('d')?.split('M')).toHaveLength(2);
    expect(svg.querySelectorAll('path.graph-arrow.is-critical')).toHaveLength(1);
    expect(svg.querySelectorAll('path.graph-edge:not(.is-critical)')).toHaveLength(1);
  });

  it('follows the stage when lines above it come and go', async () => {
    serve(graph());
    const dialog = await openGraph();
    await within(dialog).findByText('3 tickets');
    const svg = within(dialog).getByRole('group', { name: 'Dependency graph' });
    expect(svg).toHaveAttribute('height', '700');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Legend' }));
    stageSize = { w: 1200, h: 760 };
    const stage = dialog.querySelector('.graph-stage');
    if (!stage) throw new Error('no stage');
    act(() => {
      FakeResizeObserver.resize(stage);
    });
    expect(svg).toHaveAttribute('height', '760');
  });

  it('opens the ticket of a clicked node and closes', async () => {
    serve(graph());
    const dialog = await openGraph();
    await userEvent.click(
      await within(dialog).findByRole('button', { name: /^ARC-0001 Ticket 1/ }),
    );
    expect(await screen.findByRole('dialog', { name: 'Ticket ARC-0001' })).toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: 'Dependencies' })).not.toBeInTheDocument();
  });

  it('names a cycle in the data and says when nothing has dependencies', async () => {
    serve(graph({ cycleEdges: [{ from: 'ARC-0003', to: 'ARC-0001' }] }));
    const dialog = await openGraph();
    expect(await within(dialog).findByRole('alert')).toHaveTextContent(
      'Cycle in the data: ARC-0001 depends on ARC-0003. Drawn dashed in red.',
    );
  });

  it('says when no ticket has dependencies', async () => {
    serve(graph({ nodes: [], edges: [], criticalPath: [], hiddenWithoutEdges: 4 }));
    const dialog = await openGraph();
    expect(await within(dialog).findByText(EMPTY_GRAPH)).toBeInTheDocument();
    expect(within(dialog).getByText('4 without dependencies hidden')).toBeInTheDocument();
  });

  it('draws too many close nodes as plain boxes on a large screen', async () => {
    stageSize = { w: 1920, h: 1080 };
    serve(large());
    const dialog = await openGraph();
    await within(dialog).findByText('2000 tickets');
    for (let step = 0; step < 5; step++) {
      await userEvent.click(within(dialog).getByRole('button', { name: 'Zoom in' }));
    }
    expect(within(dialog).getByRole('button', { name: 'Zoom to 100 %' })).toHaveTextContent('50 %');
    const svg = within(dialog).getByRole('group', { name: 'Dependency graph' });
    // more nodes than DETAIL_NODES near the screen: all of them are plain boxes
    expect(svg.querySelectorAll('.graph-dot').length).toBeGreaterThan(0);
    expect(within(svg).queryAllByRole('button')).toHaveLength(0);
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
  });

  it('keeps 2000 tickets within the DOM budget and finds one by keyboard', async () => {
    serve(large());
    const dialog = await openGraph();
    await within(dialog).findByText('2000 tickets');
    const svg = within(dialog).getByRole('group', { name: 'Dependency graph' });
    await waitFor(() => {
      expect(svg.querySelectorAll('.graph-dot').length).toBeGreaterThan(0);
    });
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
    // fitted, the nodes are plain boxes without text
    expect(within(svg).queryAllByRole('button')).toHaveLength(0);

    // just past the scale where nodes get their text, the most full nodes fit on the screen
    for (let step = 0; step < 7; step++) {
      await userEvent.click(within(dialog).getByRole('button', { name: 'Zoom in' }));
    }
    expect(within(dialog).getByRole('button', { name: 'Zoom to 100 %' })).toHaveTextContent('48 %');
    expect(within(svg).getAllByRole('button').length).toBeGreaterThan(0);
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);

    await userEvent.click(within(dialog).getByRole('button', { name: 'Zoom to 100 %' }));
    expect(within(dialog).getByRole('button', { name: 'Zoom to 100 %' })).toHaveTextContent(
      '100 %',
    );
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
    expect(svg.querySelectorAll('[data-key]').length).toBeLessThan(200);

    const search = within(dialog).getByRole('searchbox', { name: 'Find a ticket' });
    await userEvent.type(search, 'arc-1500{Enter}');
    await waitFor(() => {
      expect(document.activeElement?.getAttribute('data-key')).toBe('ARC-1500');
    });
    await userEvent.clear(search);
    await userEvent.type(search, 'nowhere{Enter}');
    expect(await within(dialog).findByText(NOT_FOUND)).toBeInTheDocument();
  });
});
