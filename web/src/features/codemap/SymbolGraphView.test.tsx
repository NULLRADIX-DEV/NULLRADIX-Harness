import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  DEPS_ROUTE,
  answer,
  codeMapServer,
  dependency,
  deps,
  found,
  site,
  symbol,
} from '../../test/codeMapServer';
import { renderApp } from '../../test/renderApp';
import { NO_SYMBOL } from './SymbolGraphView';

const SELECTED = '/memory?project=ARC&view=code&ct=search&cq=build&cs=src/lib.rs:10';
const GRAPH = `${SELECTED}&cv=graph`;

const asked = symbol({ id: 1, qualifiedName: 'arches::build' });
const run = site({ id: 2, qualifiedName: 'arches::run', line: 30 });
const guess = site({ id: 3, qualifiedName: 'other::build', path: 'src/other.rs', line: 4 });
const leaf = site({ id: 4, qualifiedName: 'other::leaf', path: 'src/other.rs', line: 8 });

function search(router: { state: { location: { search: string } } }): URLSearchParams {
  return new URLSearchParams(router.state.location.search);
}

// run uses the asked symbol; it uses other::build by name; other::build uses other::leaf
function serve() {
  return codeMapServer({
    [DEPS_ROUTE]: () =>
      answer({
        result: deps({
          symbol: asked,
          dependencies: [
            dependency({ from: run, to: asked }),
            dependency({ from: asked, to: guess, resolution: 'by-name', proven: false }),
            dependency({ depth: 2, from: guess, to: leaf, proven: false }),
            dependency({ from: asked, to: null, end: 'external', resolution: null }),
          ],
        }),
      }),
  });
}

beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('graph-stage') ? new DOMRect(0, 0, 900, 600) : new DOMRect();
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

async function openGraph(path = GRAPH) {
  const app = renderApp(path);
  const svg = await screen.findByRole('group', { name: 'Reference graph' });
  return { ...app, svg };
}

describe('the reference graph', () => {
  it('switches from the list to the graph without a history step', async () => {
    serve();
    const { router } = renderApp(SELECTED);

    await screen.findByText('Exact references');
    // the page has a view switch of its own with a Graph in it
    const views = within(screen.getByRole('radiogroup', { name: 'View' }));
    await userEvent.click(views.getByRole('radio', { name: 'Graph' }));

    expect(await screen.findByRole('group', { name: 'Reference graph' })).toBeInTheDocument();
    expect(search(router).get('cv')).toBe('graph');
    expect(router.state.historyAction).toBe('REPLACE');
    await userEvent.click(views.getByRole('radio', { name: 'List' }));
    expect(await screen.findByText('Exact references')).toBeInTheDocument();
    expect(search(router).has('cv')).toBe(false);
  });

  it('draws the asked symbol with its users and what it uses, guesses marked', async () => {
    serve();
    const { svg } = await openGraph();

    const boxes = within(svg).getAllByRole('button');
    expect(boxes).toHaveLength(4);
    expect(within(svg).getByRole('button', { name: /^arches::build,/ })).toHaveClass('cm-asked');
    expect(within(svg).getByRole('button', { name: /^arches::run,/ })).not.toHaveClass(
      'cm-unproven',
    );
    for (const name of [/^other::build,.*by-name step$/, /^other::leaf,.*by-name step$/]) {
      expect(within(svg).getByRole('button', { name })).toHaveClass('cm-unproven');
    }
    expect(svg.querySelectorAll('path.graph-edge.cm-by-name')).toHaveLength(1);
    expect(svg.querySelectorAll('path.graph-arrow.cm-by-name')).toHaveLength(1);
    expect(svg.querySelectorAll('path.graph-edge')).toHaveLength(2);
    expect(screen.getByText('4 symbols')).toBeInTheDocument();
    expect(screen.getByText('3 links')).toBeInTheDocument();
    expect(screen.getByText('1 reference without a symbol')).toBeInTheDocument();
  });

  it('names the marks in a legend that hides on request', async () => {
    serve();
    await openGraph();

    const legend = screen.getByRole('group', { name: 'Legend of the references' });
    for (const text of ['Matched by name only', 'Behind a by-name step', 'Closes a cycle']) {
      expect(within(legend).getByText(text)).toBeInTheDocument();
    }
    await userEvent.click(screen.getByRole('button', { name: 'Legend of the references' }));
    expect(screen.queryByRole('group', { name: 'Legend of the references' })).toBeNull();
  });

  it('opens the symbol of a clicked box and of a key press and stays a graph', async () => {
    const api = serve();
    const { svg, router } = await openGraph();

    await userEvent.click(within(svg).getByRole('button', { name: /^other::build,/ }));

    expect(search(router).get('cs')).toBe('src/other.rs:4');
    expect(search(router).get('ci')).toBe('3');
    expect(search(router).get('cv')).toBe('graph');
    const again = await screen.findByRole('group', { name: 'Reference graph' });
    const box = within(again).getByRole('button', { name: /^arches::run,/ });
    act(() => {
      box.focus();
    });
    await userEvent.keyboard('{Enter}');
    expect(search(router).get('cs')).toBe('src/lib.rs:30');
    expect(search(router).get('ci')).toBe('2');
    const last = new URL(found(api.requests(DEPS_ROUTE).at(-1)).url).searchParams;
    expect([last.get('symbol'), last.get('id')]).toEqual(['src/lib.rs:30', '2']);
  });

  it('keeps the asked symbol open when its own box is clicked', async () => {
    serve();
    const { svg, router } = await openGraph();

    await userEvent.click(within(svg).getByRole('button', { name: /^arches::build,/ }));

    expect(search(router).get('cs')).toBe('src/lib.rs:10');
    expect(search(router).has('ci')).toBe(false);
  });

  it('finds a symbol a keyboard cannot reach in a graph too wide for boxes with text', async () => {
    const callers = Array.from({ length: 20 }, (_, at) =>
      dependency({
        from: site({ id: 100 + at, qualifiedName: `app::caller${String(at)}`, line: 100 + at }),
        to: asked,
      }),
    );
    codeMapServer({
      [DEPS_ROUTE]: () => answer({ result: deps({ symbol: asked, dependencies: callers }) }),
    });
    const { svg, router } = await openGraph();

    // fitted, the boxes carry no text and take no focus
    expect(within(svg).queryAllByRole('button')).toHaveLength(0);
    const box = screen.getByRole('searchbox', { name: 'Find a symbol' });
    await userEvent.type(box, 'nowhere{Enter}');
    expect(await screen.findByText(NO_SYMBOL)).toBeInTheDocument();
    await userEvent.clear(box);
    await userEvent.type(box, 'caller7{Enter}');
    await waitFor(() => {
      expect(document.activeElement?.getAttribute('data-key')).toBe('107');
    });
    expect(screen.queryByText(NO_SYMBOL)).not.toBeInTheDocument();
    await userEvent.keyboard('{Enter}');
    expect(search(router).get('ci')).toBe('107');
  });
});
