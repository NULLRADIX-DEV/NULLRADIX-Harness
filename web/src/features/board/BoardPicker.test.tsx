import { QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { useState, type ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { board } from '../../test/boardServer';
import { fakeApi, json, problem } from '../../test/fakeApi';
import type { Board } from '../boards/queries';
import { shortcuts, useShortcutListener } from '../palette/shortcuts';
import { BoardPicker } from './BoardPicker';

const MAIN = board({ id: 'main', name: 'Main', ownerName: 'Ben', openTickets: 3 });
const ROADMAP = board({ id: 'roadmap', name: 'Roadmap', ownerName: 'Cleo', openTickets: 1 });
const OPS = board({
  id: 'ops',
  projectId: 'p-ops',
  projectKey: 'OPS',
  name: 'Ops',
  ownerName: 'Dana',
  openTickets: 7,
});
const NEXUS = board({
  id: 'nexus',
  projectId: 'p-nx',
  projectKey: 'NX',
  name: 'Nexus board',
  ownerName: 'Eli',
  openTickets: 0,
});
const ALL = [MAIN, ROADMAP, OPS, NEXUS];

function project(key: string, name: string) {
  return { id: `p-${key}`, key, name, createdAt: 1, updatedAt: 1, version: 1 };
}

const PROJECTS = [
  project('ARC', 'Arches'),
  project('NX', 'Nexus'),
  project('OPS', 'Operations'),
  project('NEW', 'Fresh start'),
];

function serve(items: unknown[] = PROJECTS) {
  return fakeApi({ 'GET /api/v1/projects': () => json(200, { items }) });
}

function Choice({
  boards,
  initial = 'main',
  onChange,
}: {
  boards: readonly Board[];
  initial?: string;
  onChange?: (id: string) => void;
}) {
  const [value, setValue] = useState(initial);
  return (
    <>
      <BoardPicker
        boards={boards}
        value={value}
        onChange={(id) => {
          onChange?.(id);
          setValue(id);
        }}
      />
      <p>elsewhere</p>
      <input aria-label="Elsewhere" />
    </>
  );
}

function Keys() {
  useShortcutListener();
  return null;
}

function renderPicker(ui: ReactNode) {
  const client = createQueryClient({ retry: false });
  return render(ui, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  });
}

const trigger = () => screen.getByRole('button', { name: 'Board' });
const popover = () => screen.getByRole('dialog', { name: 'Choose board' });
const inPopover = () => within(popover());
const projectNamed = (name: string | RegExp) => inPopover().getByRole('button', { name });
const boardNamed = (name: string) =>
  inPopover().getByRole('button', { name: new RegExp(`^${name} `) });
const closed = () => {
  expect(screen.queryByRole('dialog', { name: 'Choose board' })).not.toBeInTheDocument();
};

async function open() {
  await userEvent.click(trigger());
  await screen.findByRole('dialog', { name: 'Choose board' });
}

// Waits for the project names, which arrive after the first render.
async function openNamed() {
  await open();
  await inPopover().findByRole('button', { name: 'ARC Arches 2 boards' });
}

describe('BoardPicker trigger', () => {
  it('shows the project key and board name and is named Board', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    expect(trigger()).toHaveTextContent('ARC / Main');
    expect(trigger()).toHaveAttribute('aria-haspopup', 'dialog');
    expect(trigger()).toHaveAttribute('aria-expanded', 'false');
    expect(trigger()).toHaveAccessibleDescription('ARC / Main');
    await open();
    expect(trigger()).toHaveAttribute('aria-expanded', 'true');
  });

  it('names the project in its tooltip once the projects are known', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await waitFor(() => {
      expect(trigger()).toHaveAttribute('title', 'Arches / Main');
    });
  });

  it('shows the first board for a value not in the list and goes by keys without names', async () => {
    fakeApi({ 'GET /api/v1/projects': () => problem(500, 'down', 'the daemon failed') });
    renderPicker(<Choice boards={[OPS, MAIN]} initial="gone" />);
    expect(trigger()).toHaveTextContent('OPS / Ops');
    expect(trigger()).toHaveAttribute('title', 'OPS / Ops');
    await open();
    expect(projectNamed('OPS 1 board')).toBeInTheDocument();
    expect(projectNamed('ARC 1 board')).toBeInTheDocument();
  });

  it('closes when the trigger is pressed again and gives it the focus', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await open();
    await userEvent.click(trigger());
    closed();
    expect(trigger()).toHaveFocus();
    expect(trigger()).toHaveAttribute('aria-expanded', 'false');
  });

  it('is off while there is no board', () => {
    serve();
    renderPicker(<Choice boards={[]} />);
    expect(trigger()).toBeDisabled();
  });
});

describe('BoardPicker popover content', () => {
  it('opens on the search field with both columns titled', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await open();
    expect(
      inPopover().getByRole('searchbox', { name: 'Search projects and boards' }),
    ).toHaveFocus();
    expect(inPopover().getByRole('list', { name: 'Projects' })).toBeInTheDocument();
    expect(inPopover().getByRole('list', { name: 'Boards in ARC' })).toBeInTheDocument();
  });

  it('lists projects with their board counts and boards with owner and open count', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    const projects = within(inPopover().getByRole('list', { name: 'Projects' }));
    expect(projects.getByRole('button', { name: 'NX Nexus 1 board' })).toBeInTheDocument();
    expect(projects.getByRole('button', { name: 'OPS Operations 1 board' })).toBeInTheDocument();
    expect(projects.getByRole('button', { name: 'NEW Fresh start 0 boards' })).toBeInTheDocument();
    expect(boardNamed('Main')).toHaveTextContent('Ben - 3 open');
    expect(boardNamed('Roadmap')).toHaveTextContent('Cleo - 1 open');
  });

  it('marks the current project and board with aria-current', async () => {
    serve();
    renderPicker(<Choice boards={ALL} initial="roadmap" />);
    await openNamed();
    expect(projectNamed(/^ARC/)).toHaveAttribute('aria-current', 'true');
    expect(projectNamed(/^OPS/)).not.toHaveAttribute('aria-current');
    expect(boardNamed('Roadmap')).toHaveAttribute('aria-current', 'true');
    expect(boardNamed('Main')).not.toHaveAttribute('aria-current');
    // the boards of a project only looked at are not the current ones
    await userEvent.hover(projectNamed(/^OPS/));
    expect(boardNamed('Ops')).not.toHaveAttribute('aria-current');
    expect(projectNamed(/^ARC/)).toHaveAttribute('aria-current', 'true');
  });

  it('shows the boards of the project the pointer or the focus is on', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.hover(projectNamed(/^OPS/));
    expect(inPopover().getByRole('list', { name: 'Boards in OPS' })).toBeInTheDocument();
    expect(inPopover().queryByRole('button', { name: /^Main / })).not.toBeInTheDocument();
    act(() => {
      projectNamed(/^NX/).focus();
    });
    expect(inPopover().getByRole('list', { name: 'Boards in NX' })).toBeInTheDocument();
    expect(boardNamed('Nexus board')).toBeInTheDocument();
  });

  it('filters both columns while typing, by project, board and owner', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    const search = inPopover().getByRole('searchbox');
    await userEvent.type(search, 'oper');
    expect(projectNamed(/^OPS/)).toBeInTheDocument();
    expect(inPopover().queryByRole('button', { name: /^ARC/ })).not.toBeInTheDocument();
    expect(boardNamed('Ops')).toBeInTheDocument();
    await userEvent.clear(search);
    await userEvent.type(search, 'road');
    expect(projectNamed(/^ARC/)).toBeInTheDocument();
    expect(inPopover().queryByRole('button', { name: /^OPS/ })).not.toBeInTheDocument();
    expect(boardNamed('Roadmap')).toBeInTheDocument();
    expect(inPopover().queryByRole('button', { name: /^Main / })).not.toBeInTheDocument();
    await userEvent.clear(search);
    await userEvent.type(search, 'EL');
    expect(projectNamed(/^NX/)).toBeInTheDocument();
    expect(boardNamed('Nexus board')).toHaveTextContent('Eli');
    expect(inPopover().queryByRole('button', { name: /^ARC/ })).not.toBeInTheDocument();
  });

  it('says so when nothing matches', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.type(inPopover().getByRole('searchbox'), 'zzz');
    expect(inPopover().getByText('Nothing found.')).toBeInTheDocument();
    expect(inPopover().queryByRole('list')).not.toBeInTheDocument();
  });

  it('lists a project without a board with a hint and no action', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} onChange={onChange} />);
    await openNamed();
    await userEvent.click(projectNamed(/^NEW/));
    expect(inPopover().getByRole('list', { name: 'Projects' })).toBeInTheDocument();
    expect(inPopover().getByText('No board yet. Create one under Manage boards.')).toBeVisible();
    expect(inPopover().queryByRole('list', { name: 'Boards in NEW' })).not.toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
    expect(popover()).toBeInTheDocument();
  });

  it('keeps the board column as high as the project with the most boards', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    const rows = () => inPopover().getByRole('list', { name: 'Boards in ARC' }).parentElement;
    expect(rows()?.style.getPropertyValue('--board-rows')).toBe('2');
    await userEvent.hover(projectNamed(/^OPS/));
    const ops = inPopover().getByRole('list', { name: 'Boards in OPS' }).parentElement;
    expect(ops?.style.getPropertyValue('--board-rows')).toBe('2');
    await userEvent.type(inPopover().getByRole('searchbox'), 'ops');
    const only = inPopover().getByRole('list', { name: 'Boards in OPS' }).parentElement;
    expect(only?.style.getPropertyValue('--board-rows')).toBe('1');
  });

  it('works with a single board and shows long names whole in the tooltip', async () => {
    const long = 'A very long board name that does not fit the column of the popover';
    serve([project('ARC', 'Arches with a project name that is just as long as the board')]);
    const onChange = vi.fn();
    renderPicker(<Choice boards={[board({ id: 'main', name: long })]} onChange={onChange} />);
    await open();
    await inPopover().findByRole('button', { name: /^ARC Arches with/ });
    expect(boardNamed('A very long')).toHaveAttribute('title', long);
    expect(projectNamed(/^ARC/)).toHaveAttribute(
      'title',
      'Arches with a project name that is just as long as the board',
    );
    await userEvent.click(boardNamed('A very long'));
    expect(onChange).toHaveBeenCalledExactlyOnceWith('main');
  });

  it('follows the boards while open and keeps the focus on an item that stays', async () => {
    serve();
    const view = renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}');
    expect(projectNamed(/^OPS/)).toHaveFocus();
    const added = board({ id: 'extra', name: 'Extra', ownerName: 'Fay', openTickets: 2 });
    view.rerender(<Choice boards={[...ALL, added]} />);
    expect(projectNamed(/^OPS/)).toHaveFocus();
    act(() => {
      projectNamed(/^ARC/).focus();
    });
    expect(boardNamed('Extra')).toHaveTextContent('Fay - 2 open');
    expect(projectNamed(/^ARC/)).toHaveAccessibleName('ARC Arches 3 boards');
  });

  it('moves the focus to the search when the focused item goes away', async () => {
    serve();
    const view = renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}{ArrowRight}');
    expect(boardNamed('Ops')).toHaveFocus();
    view.rerender(<Choice boards={[MAIN, ROADMAP, NEXUS]} />);
    expect(inPopover().getByRole('searchbox')).toHaveFocus();
  });
});

describe('BoardPicker keyboard', () => {
  it('moves through the projects with the arrow keys, around the ends', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}');
    expect(projectNamed(/^ARC/)).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(projectNamed(/^NX/)).toHaveFocus();
    expect(inPopover().getByRole('list', { name: 'Boards in NX' })).toBeInTheDocument();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}');
    expect(projectNamed(/^NEW/)).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(projectNamed(/^ARC/)).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(projectNamed(/^NEW/)).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(projectNamed(/^OPS/)).toHaveFocus();
  });

  it('keeps the single-key shortcuts off the project and board buttons', async () => {
    serve();
    const run = vi.fn();
    const remove = shortcuts.register({ keys: 'c', label: 'New', group: 'General', run });
    try {
      renderPicker(
        <>
          <Keys />
          <Choice boards={ALL} />
        </>,
      );
      await openNamed();
      await userEvent.keyboard('{ArrowDown}');
      expect(projectNamed(/^ARC/)).toHaveFocus();
      await userEvent.keyboard('c');
      await userEvent.keyboard('{ArrowRight}');
      expect(boardNamed('Main')).toHaveFocus();
      await userEvent.keyboard('c');
      expect(run).not.toHaveBeenCalled();
      expect(popover()).toBeInTheDocument();
      await userEvent.keyboard('{Escape}');
      await userEvent.keyboard('c');
      expect(run).toHaveBeenCalledTimes(1);
    } finally {
      remove();
    }
  });

  it('goes into the boards with ArrowRight, moves there and goes back with ArrowLeft', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}{ArrowRight}');
    expect(boardNamed('Main')).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(boardNamed('Roadmap')).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(boardNamed('Main')).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(boardNamed('Roadmap')).toHaveFocus();
    await userEvent.keyboard('{ArrowLeft}');
    expect(projectNamed(/^ARC/)).toHaveFocus();
  });

  it('goes back to the project whose boards are shown', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}{ArrowRight}');
    expect(boardNamed('Ops')).toHaveFocus();
    await userEvent.keyboard('{ArrowLeft}');
    expect(projectNamed(/^OPS/)).toHaveFocus();
  });

  it('stays on a project without boards when ArrowRight has nowhere to go', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowUp}');
    expect(inPopover().getByRole('searchbox')).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}{ArrowUp}{ArrowRight}');
    expect(projectNamed(/^NEW/)).toHaveFocus();
  });

  it('picks the first board of the shown project with Enter in the search', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} initial="roadmap" onChange={onChange} />);
    await openNamed();
    await userEvent.keyboard('{Enter}');
    expect(onChange).toHaveBeenCalledExactlyOnceWith('main');
    closed();
    expect(trigger()).toHaveFocus();
  });

  it('picks the first matching board of the first matching project with Enter', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} onChange={onChange} />);
    await openNamed();
    await userEvent.type(inPopover().getByRole('searchbox'), 'road{Enter}');
    expect(onChange).toHaveBeenCalledExactlyOnceWith('roadmap');
  });

  it('picks nothing with Enter when no board is shown', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} onChange={onChange} />);
    await openNamed();
    const search = inPopover().getByRole('searchbox');
    await userEvent.type(search, 'zzz{Enter}');
    await userEvent.clear(search);
    await userEvent.type(search, 'fresh{Enter}');
    expect(onChange).not.toHaveBeenCalled();
    expect(popover()).toBeInTheDocument();
  });

  it('picks the focused board with Enter', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} onChange={onChange} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}{ArrowRight}{ArrowDown}{Enter}');
    expect(onChange).toHaveBeenCalledExactlyOnceWith('roadmap');
    expect(trigger()).toHaveTextContent('ARC / Roadmap');
  });

  it('closes on Escape, gives the focus back and keeps the Escape from the dialog around', async () => {
    serve();
    const around = vi.fn<(key: string) => void>();
    renderPicker(
      <div
        onKeyDown={(event) => {
          around(event.key);
        }}
      >
        <Choice boards={ALL} />
      </div>,
    );
    await openNamed();
    await userEvent.keyboard('{Escape}');
    closed();
    expect(trigger()).toHaveFocus();
    expect(around).not.toHaveBeenCalled();
    await userEvent.keyboard('{Escape}');
    expect(around).toHaveBeenCalledExactlyOnceWith('Escape');
  });

  it('closes on Escape from a list too', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}{ArrowRight}{Escape}');
    closed();
    expect(trigger()).toHaveFocus();
  });
});

describe('BoardPicker choosing and closing', () => {
  it('picks a board by click, closes and gives the focus back', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} onChange={onChange} />);
    await openNamed();
    await userEvent.hover(projectNamed(/^OPS/));
    await userEvent.click(boardNamed('Ops'));
    expect(onChange).toHaveBeenCalledExactlyOnceWith('ops');
    closed();
    expect(trigger()).toHaveFocus();
    expect(trigger()).toHaveTextContent('OPS / Ops');
  });

  it('picks the first board of a project by clicking the project', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} onChange={onChange} />);
    await openNamed();
    await userEvent.click(projectNamed(/^ARC/));
    expect(onChange).toHaveBeenCalledExactlyOnceWith('main');
    closed();
  });

  it('picks the first board the search leaves when clicking a project', async () => {
    serve();
    const onChange = vi.fn();
    renderPicker(<Choice boards={ALL} initial="ops" onChange={onChange} />);
    await openNamed();
    await userEvent.type(inPopover().getByRole('searchbox'), 'road');
    await userEvent.click(projectNamed(/^ARC/));
    expect(onChange).toHaveBeenCalledExactlyOnceWith('roadmap');
  });

  it('stays open for a click inside the popover that picks nothing', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.click(inPopover().getByText('Projects'));
    await userEvent.click(inPopover().getByRole('searchbox'));
    expect(popover()).toBeInTheDocument();
  });

  it('closes on a click outside and gives the focus back to the trigger', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.click(screen.getByText('elsewhere'));
    closed();
    expect(trigger()).toHaveFocus();
  });

  it('leaves the focus where an outside click put it', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.click(screen.getByRole('textbox', { name: 'Elsewhere' }));
    closed();
    expect(screen.getByRole('textbox', { name: 'Elsewhere' })).toHaveFocus();
  });

  it('closes when the focus moves to something else', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    act(() => {
      screen.getByRole('textbox', { name: 'Elsewhere' }).focus();
    });
    closed();
    expect(screen.getByRole('textbox', { name: 'Elsewhere' })).toHaveFocus();
  });

  it('is not closed by the focus moving inside it or to its trigger', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    await openNamed();
    await userEvent.keyboard('{ArrowDown}{ArrowRight}');
    expect(popover()).toBeInTheDocument();
    act(() => {
      trigger().focus();
    });
    expect(popover()).toBeInTheDocument();
  });
});

describe('BoardPicker placement', () => {
  const size = { width: window.innerWidth, height: window.innerHeight };

  afterEach(() => {
    window.innerWidth = size.width;
    window.innerHeight = size.height;
  });

  function rectOf(left: number, top: number, width = 200, height = 38): DOMRect {
    return {
      left,
      top,
      width,
      height,
      right: left + width,
      bottom: top + height,
      x: left,
      y: top,
      toJSON: () => ({}),
    };
  }

  function viewport(width: number, height: number) {
    window.innerWidth = width;
    window.innerHeight = height;
  }

  it('sits below the trigger with its left edge', async () => {
    serve();
    viewport(1000, 800);
    renderPicker(<Choice boards={ALL} />);
    vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(rectOf(120, 60));
    await open();
    expect(popover()).toHaveStyle({
      left: '120px',
      top: '102px',
      width: '480px',
      maxHeight: '682px',
    });
  });

  it('sits above the trigger when there is more room there', async () => {
    serve();
    viewport(1000, 800);
    renderPicker(<Choice boards={ALL} />);
    vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(rectOf(120, 700));
    await open();
    expect(popover()).toHaveStyle({ left: '120px', bottom: '104px', maxHeight: '680px' });
    expect(popover().style.top).toBe('');
  });

  it('keeps a 16px margin to the window edges and takes the width of a narrow window', async () => {
    serve();
    viewport(1000, 800);
    renderPicker(<Choice boards={ALL} />);
    const spy = vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(rectOf(900, 60));
    await open();
    expect(popover()).toHaveStyle({ left: '504px', width: '480px' });
    spy.mockReturnValue(rectOf(2, 60));
    act(() => {
      fireEvent(window, new Event('resize'));
    });
    expect(popover()).toHaveStyle({ left: '16px' });
    viewport(360, 640);
    act(() => {
      fireEvent(window, new Event('resize'));
    });
    expect(popover()).toHaveStyle({ left: '16px', width: '328px' });
  });

  it('follows the trigger on a resize and a scroll outside, not on a scroll inside', async () => {
    serve();
    viewport(1000, 800);
    renderPicker(<Choice boards={ALL} />);
    const spy = vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(rectOf(120, 60));
    await open();
    spy.mockReturnValue(rectOf(120, 80));
    act(() => {
      fireEvent.scroll(inPopover().getByRole('list', { name: 'Projects' }));
    });
    expect(popover()).toHaveStyle({ top: '102px' });
    act(() => {
      fireEvent.scroll(window);
    });
    expect(popover()).toHaveStyle({ top: '122px' });
    spy.mockReturnValue(rectOf(120, 100));
    act(() => {
      fireEvent(window, new Event('resize'));
    });
    expect(popover()).toHaveStyle({ top: '142px' });
  });

  it('stops following the window once closed', async () => {
    serve();
    renderPicker(<Choice boards={ALL} />);
    const spy = vi.spyOn(trigger(), 'getBoundingClientRect');
    await open();
    await userEvent.keyboard('{Escape}');
    spy.mockClear();
    act(() => {
      fireEvent(window, new Event('resize'));
      fireEvent.scroll(window);
    });
    expect(spy).not.toHaveBeenCalled();
  });
});
