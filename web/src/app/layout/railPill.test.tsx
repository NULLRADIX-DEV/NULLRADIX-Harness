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
