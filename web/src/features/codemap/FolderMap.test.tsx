import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  GRAPH_ROUTE,
  INDEX_ROUTE,
  OTHER_REPO,
  REPO,
  STATE_ROUTE,
  codeMapServer,
  found,
  graph,
  graphNode,
  index,
  mapOf,
} from '../../test/codeMapServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { FakeResizeObserver } from '../../test/resizeObserver';
import { NOT_FOUND } from './FolderMap';
import { WATCH_MS } from './queries';
import type { CodeGraph, CodeGraphEdge } from './queries';

const MAP = '/memory?project=ARC&view=code';
// the ceiling the performance plan sets for a page
const DOM_LIMIT = 5000;

function edge(from: string, to: string, references = 1): CodeGraphEdge {
  return { from, to, references };
}

// api refers to app and app to store and util; docs is referred to by none
function layers(): CodeGraph {
  return graph({
    nodes: [
      graphNode({ folder: 'crates/store/src', files: 1, symbols: 5 }),
      graphNode({ folder: 'crates/app/src', files: 4, symbols: 20 }),
      graphNode({ folder: 'crates/api/src', files: 2, symbols: 9 }),
      graphNode({ folder: 'util', files: 1, symbols: 1 }),
      graphNode({ folder: 'docs', files: 1, symbols: 0 }),
    ],
    edges: [
      edge('crates/store/src', 'crates/app/src', 9),
      edge('crates/app/src', 'crates/api/src', 3),
      edge('util', 'crates/app/src', 1),
    ],
  });
}

function serve(answer: CodeGraph = layers()) {
  return codeMapServer({ [GRAPH_ROUTE]: () => json(200, answer) });
}

function search(router: { state: { location: { search: string } } }): URLSearchParams {
  return new URLSearchParams(router.state.location.search);
}

// Chains of 40 folders with edges between them, 2000 in all.
function large(): CodeGraph {
  const nodes = Array.from({ length: 2000 }, (_, at) =>
    graphNode({ folder: `d${String(at + 1).padStart(4, '0')}` }),
  );
  const edges = nodes.flatMap((each, at) =>
    at % 40 === 0 ? [] : [edge(nodes[at - 1]?.folder ?? '', each.folder, (at % 20) + 1)],
  );
  return graph({ nodes, edges });
}

// jsdom lays nothing out; the stage gets the size of a window
let stageSize = { w: 1200, h: 700 };

beforeEach(() => {
  stageSize = { w: 1200, h: 700 };
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('graph-stage')
      ? new DOMRect(0, 0, stageSize.w, stageSize.h)
      : new DOMRect();
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

async function openMap(path = MAP) {
  const app = renderApp(path);
  const svg = await screen.findByRole('group', { name: 'Folder map' });
  return { ...app, svg };
}

describe('the folder map', () => {
  it('is the first tab and the one shown for an address without a tab', async () => {
    const api = serve();
    const { svg } = await openMap();

    expect(screen.getAllByRole('tab').map((tab) => tab.textContent)).toEqual([
      'Map',
      'Folders',
      'Search',
      'Outline',
    ]);
    expect(screen.getByRole('tab', { name: 'Map' })).toHaveAttribute('aria-selected', 'true');
    expect(svg).toBeInTheDocument();
    const asked = new URL(api.requests(GRAPH_ROUTE)[0]?.url ?? '').searchParams;
    expect(asked.get('repository')).toBe(REPO.name);
  });

  it('keeps the addresses of the other tabs working', async () => {
    serve();
    renderApp(`${MAP}&ct=modules`);

    expect(await screen.findByRole('list', { name: 'Folders' })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Folders' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.queryByRole('group', { name: 'Folder map' })).not.toBeInTheDocument();
  });

  it('draws a box for each folder with its counts and the end of a long path', async () => {
    serve();
    const { svg } = await openMap();

    const box = within(svg).getByRole('button', { name: 'crates/app/src, 4 files, 20 symbols' });
    expect(within(box).getByText('crates/app/src')).toBeInTheDocument();
    expect(within(box).getByText('4 files, 20 symbols')).toBeInTheDocument();
    expect(within(svg).getByRole('button', { name: 'util, 1 file, 1 symbol' })).toBeInTheDocument();
    expect(within(svg).getAllByRole('button')).toHaveLength(5);
    expect(screen.getByText('5 folders')).toBeInTheDocument();
    expect(screen.getByText('3 links')).toBeInTheDocument();
  });

  it('shortens a path from the left so its last segments show', async () => {
    serve(
      graph({
        nodes: [graphNode({ folder: 'crates/runner/src/windows/process', files: 2, symbols: 3 })],
      }),
    );
    const { svg } = await openMap();

    const box = within(svg).getByRole('button', {
      name: 'crates/runner/src/windows/process, 2 files, 3 symbols',
    });
    expect(within(box).getByText('.../src/windows/process')).toBeInTheDocument();
    expect(box.querySelector('title')).toHaveTextContent('crates/runner/src/windows/process');
  });

  it('names the root folder', async () => {
    serve(graph({ nodes: [graphNode({ folder: '.', files: 1, symbols: 1 })] }));
    const { svg } = await openMap();

    expect(
      within(svg).getByRole('button', { name: 'Repository root, 1 file, 1 symbol' }),
    ).toBeInTheDocument();
  });

  it('draws an arrow from each folder referred to, wider for more references', async () => {
    serve();
    const { svg } = await openMap();

    const edges = svg.querySelectorAll('path.graph-edge');
    const classes = [...edges].map((each) => each.getAttribute('class'));
    // 9 references are the fourth look, 3 the second and 1 the first
    expect(classes).toEqual(
      expect.arrayContaining(['graph-edge is-w4', 'graph-edge is-w2', 'graph-edge is-w1']),
    );
    expect(svg.querySelectorAll('path.graph-arrow')).toHaveLength(3);
    expect(svg.querySelectorAll('.is-cycle')).toHaveLength(0);
  });

  it('draws the reference closing a cycle of three folders dashed and names it in the legend', async () => {
    serve(
      graph({
        nodes: [graphNode({ folder: 'a' }), graphNode({ folder: 'b' }), graphNode({ folder: 'c' })],
        edges: [edge('a', 'b', 5), edge('b', 'c', 3)],
        cycleEdges: [edge('c', 'a', 2)],
      }),
    );
    const { svg } = await openMap();

    expect(svg.querySelectorAll('path.graph-edge.is-cycle')).toHaveLength(1);
    expect(svg.querySelectorAll('path.graph-arrow.is-cycle')).toHaveLength(1);
    expect(screen.getByText('3 links')).toBeInTheDocument();
    const legend = screen.getByRole('group', { name: 'Legend' });
    expect(within(legend).getByText('Closes a cycle')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Legend' }));
    expect(screen.queryByRole('group', { name: 'Legend' })).not.toBeInTheDocument();
  });

  it('highlights the neighbours of a hovered folder and dims the rest', async () => {
    serve();
    const { svg } = await openMap();

    const app = within(svg).getByRole('button', { name: /^crates\/app\/src,/ });
    await userEvent.hover(app);

    expect(svg).toHaveClass('has-hover');
    expect(app).toHaveClass('is-hovered');
    // what it refers to and what refers to it are neighbours, the rest is dimmed
    for (const name of [/^crates\/store\/src,/, /^crates\/api\/src,/, /^util,/]) {
      expect(within(svg).getByRole('button', { name })).toHaveClass('is-neighbor');
    }
    expect(within(svg).getByRole('button', { name: /^docs,/ })).toHaveClass('is-dimmed');
    // one path per width: the edges from store (9) and from util (1) arrive at the folder
    expect(svg.querySelectorAll('path.graph-edge.is-upstream')).toHaveLength(2);
    expect(svg.querySelectorAll('path.graph-edge.is-downstream')).toHaveLength(1);
    await userEvent.unhover(app);
    expect(svg).not.toHaveClass('has-hover');
  });

  it('opens the outline at the folder of a clicked box and of a key press', async () => {
    serve();
    const { svg, router } = await openMap();

    await userEvent.click(within(svg).getByRole('button', { name: /^crates\/api\/src,/ }));

    expect(search(router).get('ct')).toBe('outline');
    expect(search(router).get('cp')).toBe('crates/api/src');
    await userEvent.click(await screen.findByRole('tab', { name: 'Map' }));
    expect(search(router).has('ct')).toBe(false);
    const map = await screen.findByRole('group', { name: 'Folder map' });
    const util = within(map).getByRole('button', { name: /^util,/ });
    act(() => {
      util.focus();
    });
    await userEvent.keyboard('{Enter}');
    expect(search(router).get('ct')).toBe('outline');
    expect(search(router).get('cp')).toBe('util');
  });

  it('zooms with the buttons and fits again', async () => {
    serve();
    await openMap();

    const value = screen.getByRole('button', { name: 'Zoom to 100 %' });
    const before = value.textContent;
    await userEvent.click(screen.getByRole('button', { name: 'Zoom in' }));
    expect(value.textContent).not.toBe(before);
    await userEvent.click(screen.getByRole('button', { name: 'Fit' }));
    expect(value.textContent).toBe(before);
    await userEvent.click(value);
    expect(value).toHaveTextContent('100 %');
  });

  it('finds a folder by the end of its path, focuses it and says when none matches', async () => {
    serve();
    await openMap();

    const box = screen.getByRole('searchbox', { name: 'Find a folder' });
    await userEvent.type(box, 'app/src{Enter}');
    await waitFor(() => {
      expect(document.activeElement?.getAttribute('data-key')).toBe('crates/app/src');
    });
    await userEvent.clear(box);
    await userEvent.type(box, 'nowhere{Enter}');
    expect(await screen.findByText(NOT_FOUND)).toBeInTheDocument();
    await userEvent.type(box, 'x');
    expect(screen.queryByText(NOT_FOUND)).not.toBeInTheDocument();
  });

  it('takes a path longer than a hundred characters whole when it searches', async () => {
    const long = `${'segment/'.repeat(18)}end`;
    serve(
      graph({
        // the longer path comes first, so a search cut short would land on it
        nodes: [graphNode({ folder: `${long}/more` }), graphNode({ folder: long })],
      }),
    );
    await openMap();

    expect(long.length).toBeGreaterThan(100);
    const box = screen.getByRole('searchbox', { name: 'Find a folder' });
    await userEvent.type(box, `${long}{Enter}`);
    await waitFor(() => {
      expect(document.activeElement?.getAttribute('data-key')).toBe(long);
    });
  });

  it('counts the folders and links left out', async () => {
    serve(graph({ foldersLeftOut: 7, edgesLeftOut: 1 }));
    await openMap();

    expect(screen.getByText('7 folders left out')).toBeInTheDocument();
    expect(screen.getByText('1 link left out')).toBeInTheDocument();
  });

  it('says nothing is left out when nothing is', async () => {
    serve();
    await openMap();

    expect(screen.queryByText(/left out/)).not.toBeInTheDocument();
  });

  it('says a map without files is empty', async () => {
    serve(graph({ nodes: [] }));
    renderApp(MAP);

    expect(await screen.findByText('The map holds no files.')).toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'Folder map' })).not.toBeInTheDocument();
  });

  it('shows a skeleton while the graph loads', async () => {
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    codeMapServer({
      [GRAPH_ROUTE]: async () => {
        await gate;
        return json(200, layers());
      },
    });
    renderApp(MAP);

    expect(await screen.findByText('Loading the folder map')).toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'Folder map' })).not.toBeInTheDocument();
    release();
    expect(await screen.findByRole('group', { name: 'Folder map' })).toBeInTheDocument();
  });

  it('shows why the graph failed and reads it again on retry', async () => {
    let fail = true;
    const api = codeMapServer({
      [GRAPH_ROUTE]: () => (fail ? problem(500, 'internal', 'boom') : json(200, layers())),
    });
    renderApp(MAP);

    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load the folder map.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByRole('group', { name: 'Folder map' })).toBeInTheDocument();
    expect(api.requests(GRAPH_ROUTE)).toHaveLength(2);
  });

  it('reads the graph again on Reload', async () => {
    const api = serve();
    await openMap();

    await userEvent.click(screen.getByRole('button', { name: 'Reload' }));

    await waitFor(() => {
      expect(api.requests(GRAPH_ROUTE)).toHaveLength(2);
    });
  });

  it('reads the graph of the repository that is chosen', async () => {
    const api = codeMapServer({
      [STATE_ROUTE]: () =>
        json(200, {
          project: 'p',
          omitted: 0,
          repositories: [
            { repository: REPO, map: index() },
            { repository: OTHER_REPO, map: index() },
          ],
        }),
      [GRAPH_ROUTE]: (request) => {
        const other = new URL(request.url).searchParams.get('repository') === OTHER_REPO.name;
        return json(
          200,
          graph({ nodes: [graphNode({ folder: other ? 'span' : 'src', files: 1, symbols: 1 })] }),
        );
      },
    });
    const { svg } = await openMap();
    expect(within(svg).getByRole('button', { name: /^src,/ })).toBeInTheDocument();

    await userEvent.click(screen.getByRole('radio', { name: 'bridges' }));

    const other = await screen.findByRole('group', { name: 'Folder map' });
    expect(await within(other).findByRole('button', { name: /^span,/ })).toBeInTheDocument();
    expect(api.requests(GRAPH_ROUTE)).toHaveLength(2);
  });

  it('is read again when the map is built again', async () => {
    let asked = false;
    let reads = 0;
    const api = codeMapServer({
      [STATE_ROUTE]: () => {
        if (!asked) return mapOf();
        reads += 1;
        return reads < 2 ? mapOf(index({ state: 'indexing' })) : mapOf(index({ indexedAt: 2 }));
      },
      [INDEX_ROUTE]: () => {
        asked = true;
        return json(202, { repositories: [REPO] });
      },
      [GRAPH_ROUTE]: () =>
        json(200, graph({ nodes: [graphNode({ folder: asked ? 'fresh' : 'old' })] })),
    });
    const { svg } = await openMap();
    expect(within(svg).getByRole('button', { name: /^old,/ })).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Index now' }));

    const again = await screen.findByRole(
      'button',
      { name: /^fresh,/ },
      { timeout: WATCH_MS * 4 + 1000 },
    );
    expect(again).toBeInTheDocument();
    expect(api.requests(GRAPH_ROUTE).length).toBeGreaterThanOrEqual(2);
  });

  it('does not read the graph again when the tab is shown again', async () => {
    const api = serve();
    await openMap();

    await userEvent.click(screen.getByRole('tab', { name: 'Folders' }));
    await userEvent.click(screen.getByRole('tab', { name: 'Map' }));

    expect(await screen.findByRole('group', { name: 'Folder map' })).toBeInTheDocument();
    expect(api.requests(GRAPH_ROUTE)).toHaveLength(1);
  });

  it('reads the graph again when the tab is shown after the map was built again', async () => {
    let asked = false;
    let reads = 0;
    const api = codeMapServer({
      [STATE_ROUTE]: () => {
        if (!asked) return mapOf();
        reads += 1;
        return reads < 2 ? mapOf(index({ state: 'indexing' })) : mapOf(index({ indexedAt: 2 }));
      },
      [INDEX_ROUTE]: () => {
        asked = true;
        return json(202, { repositories: [REPO] });
      },
      [GRAPH_ROUTE]: () =>
        json(200, graph({ nodes: [graphNode({ folder: asked ? 'fresh' : 'old' })] })),
    });
    await openMap();
    await userEvent.click(screen.getByRole('tab', { name: 'Folders' }));

    await userEvent.click(screen.getByRole('button', { name: 'Index now' }));
    await screen.findByText('The map is being rebuilt.');
    await waitFor(
      () => {
        expect(screen.queryByText('The map is being rebuilt.')).not.toBeInTheDocument();
      },
      { timeout: WATCH_MS * 4 + 1000 },
    );
    expect(api.requests(GRAPH_ROUTE)).toHaveLength(1);
    await userEvent.click(screen.getByRole('tab', { name: 'Map' }));

    expect(await screen.findByRole('button', { name: /^fresh,/ })).toBeInTheDocument();
    expect(api.requests(GRAPH_ROUTE)).toHaveLength(2);
  });

  it('follows the stage when lines above it come and go', async () => {
    serve();
    const { svg } = await openMap();

    expect(svg).toHaveAttribute('height', '700');
    stageSize = { w: 1200, h: 760 };
    const stage = found(document.querySelector('.graph-stage'));
    act(() => {
      FakeResizeObserver.resize(stage);
    });
    expect(svg).toHaveAttribute('height', '760');
  });
});

describe('a map of 2000 folders', () => {
  it('stays within the DOM budget and finds a folder by keyboard', async () => {
    serve(large());
    const { svg } = await openMap();

    await screen.findByText('2000 folders');
    await waitFor(() => {
      expect(svg.querySelectorAll('.graph-dot').length).toBeGreaterThan(0);
    });
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
    // fitted, the boxes carry no text
    expect(within(svg).queryAllByRole('button')).toHaveLength(0);

    await userEvent.click(screen.getByRole('button', { name: 'Zoom to 100 %' }));
    expect(screen.getByRole('button', { name: 'Zoom to 100 %' })).toHaveTextContent('100 %');
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
    expect(svg.querySelectorAll('[data-key]').length).toBeLessThan(200);

    const box = screen.getByRole('searchbox', { name: 'Find a folder' });
    await userEvent.type(box, 'd1500{Enter}');
    await waitFor(() => {
      expect(document.activeElement?.getAttribute('data-key')).toBe('d1500');
    });
    expect(document.querySelectorAll('*').length).toBeLessThan(DOM_LIMIT);
  });
});
