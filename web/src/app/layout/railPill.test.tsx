import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi, type MockInstance } from 'vitest';
import {
  INTERFACE_CACHE_KEY,
  INTERFACE_DEFAULTS,
  interfaceKeys,
  type InterfaceSettings,
} from '../../shared/lib/interfaceSettings';
import { fakeApi, interfaceServer } from '../../test/fakeApi';
import { mockMatchMedia } from '../../test/matchMedia';
import { renderApp } from '../../test/renderApp';
import { LAPTOP_QUERY, SIDEBAR_STORAGE_KEY } from './sidebar';

const REDUCED = '(prefers-reduced-motion: reduce)';

// A row of the collapsed sidebar as the browser would lay it out.
const ROW = { left: 12, top: 100, width: 42, height: 44 };

function layOut() {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
    () => new DOMRect(ROW.left, ROW.top, ROW.width, ROW.height),
  );
}

// The page with the sidebar collapsed and the settings the daemon would answer.
function renderCollapsed(seed: Partial<InterfaceSettings> = {}) {
  const settings = { ...INTERFACE_DEFAULTS, ...seed, saved: true };
  window.localStorage.setItem(INTERFACE_CACHE_KEY, JSON.stringify(settings));
  window.localStorage.setItem(SIDEBAR_STORAGE_KEY, 'collapsed');
  fakeApi(interfaceServer(settings).routes);
  return renderApp('/board');
}

function sidebar(): HTMLElement {
  const aside = screen.getByRole('navigation', { name: 'Main navigation' }).closest('aside');
  if (!aside) throw new Error('no sidebar');
  return aside;
}

function pill(): HTMLElement | null {
  return sidebar().querySelector('.rail-pill');
}

function copy(): HTMLElement {
  const found = sidebar().querySelector<HTMLElement>('.rail-pill-content:not(.is-ghost)');
  if (!found) throw new Error('no copy of the entry');
  return found;
}

function inbox(): HTMLElement {
  return within(screen.getByRole('navigation', { name: 'Main navigation' })).getByRole('link', {
    name: 'Inbox',
  });
}

function mainNav(): HTMLElement {
  return screen.getByRole('navigation', { name: 'Main navigation' });
}

function search(): HTMLElement {
  return within(sidebar()).getByRole('button', { name: 'Search' });
}

const PALETTE = { name: 'Search and commands' };

function bodyWidth(): string {
  const body = sidebar().querySelector<HTMLElement>('.rail-pill-blob.is-body');
  if (!body) throw new Error('no body');
  return body.style.width;
}

let frames: FrameRequestCallback[] = [];
let frameRequests: MockInstance<typeof window.requestAnimationFrame>;

// Runs the animation frames that were asked for, until nothing asks for another.
function flushFrames() {
  act(() => {
    for (let count = 0; count < 300 && frames.length > 0; count += 1) {
      const due = frames;
      frames = [];
      const now = performance.now() + count * 16;
      for (const frame of due) frame(now);
    }
  });
}

beforeEach(() => {
  frames = [];
  frameRequests = vi.spyOn(window, 'requestAnimationFrame').mockImplementation((frame) => {
    frames.push(frame);
    return frames.length;
  });
  layOut();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('the liquid pill of the collapsed sidebar', () => {
  it('shows the name of the entry under the pointer and lets go of it again', async () => {
    renderCollapsed();
    expect(sidebar()).toHaveClass('rail-liquid');
    expect(pill()).not.toHaveClass('is-open');

    fireEvent.pointerOver(inbox());
    expect(pill()).toHaveClass('is-open');
    expect(copy()).toHaveTextContent('Inbox');
    expect(copy()).toHaveAttribute('href', '/inbox');
    expect(inbox()).toHaveAttribute('data-rail-pill');

    fireEvent.pointerOver(screen.getByRole('link', { name: 'Board' }));
    expect(copy()).toHaveTextContent('Board');
    expect(inbox()).not.toHaveAttribute('data-rail-pill');

    fireEvent.pointerLeave(sidebar());
    await waitFor(() => {
      expect(screen.getByRole('link', { name: 'Board' })).not.toHaveAttribute('data-rail-pill');
    });
    // it draws back into the sidebar before it is gone
    expect(pill()).toHaveClass('is-open');
    flushFrames();
    expect(pill()).not.toHaveClass('is-open');
  });

  it('is not there while the sidebar is expanded', () => {
    window.localStorage.setItem(INTERFACE_CACHE_KEY, JSON.stringify(INTERFACE_DEFAULTS));
    fakeApi();
    renderApp('/board');
    expect(sidebar()).not.toHaveClass('collapsed');
    expect(sidebar()).not.toHaveClass('rail-liquid');
    expect(pill()).toBeNull();
    fireEvent.pointerOver(inbox());
    expect(inbox()).not.toHaveAttribute('data-rail-pill');
  });

  it('comes with the collapse and goes with the expansion', async () => {
    window.localStorage.setItem(
      INTERFACE_CACHE_KEY,
      JSON.stringify({ ...INTERFACE_DEFAULTS, saved: true }),
    );
    fakeApi();
    renderApp('/board');
    expect(pill()).toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'Collapse sidebar' }));
    expect(pill()).not.toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'Expand sidebar' }));
    expect(pill()).toBeNull();
  });

  it('shows for the keyboard too', async () => {
    renderCollapsed();
    expect(pill()).not.toHaveClass('is-open');
    act(() => {
      inbox().focus();
    });
    expect(pill()).toHaveClass('is-open');
    expect(copy()).toHaveTextContent('Inbox');
    expect(inbox()).toHaveAttribute('data-rail-pill');

    act(() => {
      inbox().blur();
    });
    await waitFor(() => {
      expect(inbox()).not.toHaveAttribute('data-rail-pill');
    });
    flushFrames();
    expect(pill()).not.toHaveClass('is-open');
  });

  it('stays shut for a focus that came from a click', () => {
    renderCollapsed();
    const original = Object.getOwnPropertyDescriptor(Element.prototype, 'matches');
    const matches = original?.value as Element['matches'];
    vi.spyOn(Element.prototype, 'matches').mockImplementation(function (
      this: Element,
      selector: string,
    ) {
      return selector !== ':focus-visible' && matches.call(this, selector);
    });
    act(() => {
      inbox().focus();
    });
    expect(pill()).not.toHaveClass('is-open');
  });

  it('shows nothing for a touch', () => {
    renderCollapsed();
    fireEvent.pointerOver(inbox(), { pointerType: 'touch' });
    expect(pill()).not.toHaveClass('is-open');
    expect(inbox()).not.toHaveAttribute('data-rail-pill');
  });

  it('goes away on Escape', async () => {
    renderCollapsed();
    fireEvent.pointerOver(inbox());
    expect(pill()).toHaveClass('is-open');
    fireEvent.keyDown(inbox(), { key: 'Escape' });
    await waitFor(() => {
      expect(inbox()).not.toHaveAttribute('data-rail-pill');
    });
  });

  it('keeps the link and its name for assistive technology', () => {
    renderCollapsed();
    fireEvent.pointerOver(inbox());
    expect(pill()).toHaveAttribute('aria-hidden', 'true');
    expect(copy()).toHaveAttribute('tabindex', '-1');
    // the copy is hidden, so the one link of this name is the entry itself
    expect(screen.getAllByRole('link', { name: 'Inbox' })).toEqual([inbox()]);
    // the pill shows the name, so no tooltip repeats it
    expect(inbox()).not.toHaveAttribute('title');
  });

  it('takes the click on its copy for the entry', async () => {
    const { router } = renderCollapsed();
    fireEvent.pointerOver(inbox());
    fireEvent.click(copy());
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/inbox');
    });
  });

  it('flows out of the sidebar while motion is allowed', () => {
    renderCollapsed();
    fireEvent.pointerOver(inbox());
    expect(frameRequests).toHaveBeenCalled();
    // the body starts as wide as the entry and has not grown yet
    expect(bodyWidth()).toBe('42px');
  });

  it('shows the pill in full at once for reduced motion', async () => {
    mockMatchMedia((query) => query === REDUCED);
    renderCollapsed();
    fireEvent.pointerOver(inbox());
    expect(pill()).toHaveClass('is-open');
    expect(frameRequests).not.toHaveBeenCalled();
    expect(bodyWidth()).toBe('54px');
    expect(copy()).toHaveStyle({ opacity: '1' });

    fireEvent.pointerLeave(sidebar());
    await waitFor(() => {
      expect(pill()).not.toHaveClass('is-open');
    });
  });

  it('follows the laptop width into the collapsed look', () => {
    mockMatchMedia((query) => query === LAPTOP_QUERY);
    window.localStorage.setItem(
      INTERFACE_CACHE_KEY,
      JSON.stringify({ ...INTERFACE_DEFAULTS, saved: true }),
    );
    fakeApi();
    renderApp('/board');
    expect(sidebar()).toHaveClass('collapsed', 'rail-liquid');
    expect(pill()).not.toBeNull();
  });
});

describe('the icons setting', () => {
  it('keeps the plain collapsed sidebar with its tooltips and no pill', () => {
    renderCollapsed({ railHover: 'icons' });
    expect(sidebar()).toHaveClass('collapsed');
    expect(sidebar()).not.toHaveClass('rail-liquid');
    expect(pill()).toBeNull();
    fireEvent.pointerOver(inbox());
    act(() => {
      inbox().focus();
    });
    expect(inbox()).not.toHaveAttribute('data-rail-pill');
    expect(inbox()).toHaveAttribute('title', 'Inbox');
  });

  it('takes the pill away when the setting changes', async () => {
    const { queryClient } = renderCollapsed();
    expect(pill()).not.toBeNull();
    await waitFor(() => {
      expect(queryClient.getQueryState(interfaceKeys.all)?.status).toBe('success');
    });
    act(() => {
      queryClient.setQueryData(interfaceKeys.all, {
        ...INTERFACE_DEFAULTS,
        railHover: 'icons',
        saved: true,
      });
    });
    await waitFor(() => {
      expect(pill()).toBeNull();
    });
  });
});

describe('the rules of the pill', () => {
  it('closes when the list of entries scrolls under the pointer', () => {
    renderCollapsed();
    fireEvent.pointerOver(inbox());
    expect(pill()).toHaveClass('is-open');
    // a scroll does not bubble: it is the list that scrolls, not the sidebar
    fireEvent.scroll(mainNav());
    expect(pill()).not.toHaveClass('is-open');
    expect(inbox()).not.toHaveAttribute('data-rail-pill');
  });

  it('keeps the pill of the entry that holds the keyboard focus while the list scrolls', () => {
    renderCollapsed();
    act(() => {
      inbox().focus();
    });
    expect(pill()).toHaveClass('is-open');
    fireEvent.scroll(mainNav());
    expect(pill()).toHaveClass('is-open');
    expect(inbox()).toHaveAttribute('data-rail-pill');
  });

  it('closes when the window changes its size', () => {
    renderCollapsed();
    fireEvent.pointerOver(inbox());
    expect(pill()).toHaveClass('is-open');
    act(() => {
      window.dispatchEvent(new Event('resize'));
    });
    expect(pill()).not.toHaveClass('is-open');
    expect(inbox()).not.toHaveAttribute('data-rail-pill');
  });

  it('stays shut after a click on a button until the pointer leaves the sidebar', () => {
    renderCollapsed();
    fireEvent.pointerOver(search());
    expect(search()).toHaveAttribute('data-rail-pill');
    fireEvent.click(search());
    expect(search()).not.toHaveAttribute('data-rail-pill');
    // the pointer still lies on the button
    fireEvent.pointerOver(search());
    expect(search()).not.toHaveAttribute('data-rail-pill');
    fireEvent.pointerLeave(sidebar());
    fireEvent.pointerOver(search());
    expect(search()).toHaveAttribute('data-rail-pill');
  });

  it('passes a click on the copy of a button to the button', async () => {
    renderCollapsed();
    fireEvent.pointerOver(search());
    expect(copy()).toHaveTextContent('Search');
    fireEvent.click(copy());
    expect(await screen.findByRole('dialog', PALETTE)).toBeInTheDocument();
    expect(search()).not.toHaveAttribute('data-rail-pill');
  });

  it('keeps the focus off the copy while it is pressed', async () => {
    renderCollapsed();
    fireEvent.pointerOver(search());
    await userEvent.pointer({ keys: '[MouseLeft>]', target: copy() });
    expect(copy()).not.toHaveFocus();
  });

  it('gives the focus back to the button, not to its copy, when the dialog it opened closes', async () => {
    renderCollapsed();
    fireEvent.pointerOver(search());
    await userEvent.click(copy());
    expect(await screen.findByRole('dialog', PALETTE)).toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog', PALETTE)).not.toBeInTheDocument();
    });
    expect(search()).toHaveFocus();
  });

  it('lets the entry under the pointer wait while the sidebar changes its width', () => {
    renderCollapsed();
    const aside = sidebar();
    const animations = (running: boolean) => {
      Object.defineProperty(aside, 'getAnimations', {
        configurable: true,
        value: () => (running ? [{ transitionProperty: 'width', playState: 'running' }] : []),
      });
    };
    animations(true);
    fireEvent.pointerOver(inbox());
    expect(pill()).not.toHaveClass('is-open');
    expect(inbox()).not.toHaveAttribute('data-rail-pill');

    animations(false);
    act(() => {
      aside.dispatchEvent(Object.assign(new Event('transitionend'), { propertyName: 'width' }));
    });
    expect(pill()).toHaveClass('is-open');
    expect(inbox()).toHaveAttribute('data-rail-pill');
  });

  it('shows what changes in the entry while the pill is open', async () => {
    renderCollapsed();
    fireEvent.pointerOver(inbox());
    expect(copy()).toHaveTextContent('Inbox');
    const name = inbox().querySelector('.nav-label');
    if (!name) throw new Error('no name');
    act(() => {
      name.textContent = 'Mail';
    });
    await waitFor(() => {
      expect(copy()).toHaveTextContent('Mail');
    });
  });

  it('lets go of everything when the setting switches the pill off while it is open', async () => {
    const { queryClient } = renderCollapsed();
    await waitFor(() => {
      expect(queryClient.getQueryState(interfaceKeys.all)?.status).toBe('success');
    });
    const cancel = vi.spyOn(window, 'cancelAnimationFrame');
    fireEvent.pointerOver(inbox());
    expect(inbox()).toHaveAttribute('data-rail-pill');
    expect(frames.length).toBeGreaterThan(0);

    act(() => {
      queryClient.setQueryData(interfaceKeys.all, {
        ...INTERFACE_DEFAULTS,
        railHover: 'icons',
        saved: true,
      });
    });
    await waitFor(() => {
      expect(pill()).toBeNull();
    });
    expect(cancel).toHaveBeenCalled();
    expect(document.querySelector('[data-rail-pill]')).toBeNull();
    expect(inbox()).toHaveAttribute('title', 'Inbox');
  });
});

describe('the tooltips beside the pill', () => {
  it('leaves the native title of Search and Manage boards to the pill, and keeps the shortcut hint', () => {
    renderCollapsed();
    expect(search()).not.toHaveAttribute('title');
    expect(within(sidebar()).getByRole('button', { name: 'Manage boards' })).not.toHaveAttribute(
      'title',
    );
    // the hint of the shortcut is not in the pill
    expect(within(sidebar()).getByRole('button', { name: 'Expand sidebar' })).toHaveAttribute(
      'title',
      expect.stringMatching(/^Expand sidebar \(/),
    );
  });

  it('keeps them with the icons setting and in the expanded sidebar', () => {
    renderCollapsed({ railHover: 'icons' });
    expect(search()).toHaveAttribute('title', 'Search boards, tickets, settings and actions');
    expect(within(sidebar()).getByRole('button', { name: 'Manage boards' })).toHaveAttribute(
      'title',
      'Manage boards',
    );
  });

  it('keeps them in the expanded sidebar', () => {
    window.localStorage.setItem(
      INTERFACE_CACHE_KEY,
      JSON.stringify({ ...INTERFACE_DEFAULTS, saved: true }),
    );
    fakeApi();
    renderApp('/board');
    expect(sidebar()).not.toHaveClass('collapsed');
    expect(search()).toHaveAttribute('title', 'Search boards, tickets, settings and actions');
  });
});
