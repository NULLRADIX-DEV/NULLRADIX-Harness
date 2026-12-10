import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { renderApp } from '../../test/renderApp';
import { SECTIONS } from './content';

function offline() {
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Promise.reject(new TypeError('offline'))),
  );
}

function sectionLinks() {
  return within(screen.getByRole('navigation', { name: 'Sections of the guide' }));
}

// The row of a step in a list of the page.
function rowOf(list: string, title: string) {
  const row = within(screen.getByRole('list', { name: list }))
    .getByText(title)
    .closest('li');
  if (row === null) throw new Error(`${title} has no row`);
  return within(row);
}

describe('the guide page', () => {
  it('opens from the Guide entry of the sidebar', async () => {
    offline();
    renderApp('/board');
    await userEvent.click(
      within(screen.getByRole('navigation', { name: 'Main navigation' })).getByRole('link', {
        name: 'Guide',
      }),
    );
    expect(await screen.findByRole('heading', { level: 1, name: 'Guide' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Guide' })).toHaveAttribute('aria-current', 'page');
  });

  it('has a section for each jump link, named by its heading', () => {
    offline();
    renderApp('/guide');
    const links = sectionLinks().getAllByRole('link');
    expect(links.map((link) => link.textContent)).toEqual(SECTIONS.map(({ title }) => title));
    for (const [at, section] of SECTIONS.entries()) {
      expect(links[at]).toHaveAttribute('href', `/guide#${section.id}`);
      const region = screen.getByRole('region', { name: section.title });
      expect(region).toHaveAttribute('id', section.id);
      expect(within(region).getByRole('heading', { level: 2, name: section.title })).toBeVisible();
    }
  });

  it('moves the view and the focus to the section a jump link names', async () => {
    offline();
    const scroll = vi.spyOn(Element.prototype, 'scrollIntoView');
    renderApp('/guide');

    await userEvent.click(sectionLinks().getByRole('link', { name: 'Terminal' }));

    expect(screen.getByRole('heading', { level: 2, name: 'Terminal' })).toHaveFocus();
    expect(scroll.mock.contexts.at(-1)).toBe(screen.getByRole('region', { name: 'Terminal' }));
  });

  it('opens at the setup when the address names it', () => {
    offline();
    const scroll = vi.spyOn(Element.prototype, 'scrollIntoView');
    renderApp('/guide#setup');

    expect(screen.getByRole('heading', { level: 2, name: 'Setup' })).toHaveFocus();
    expect(scroll.mock.contexts.at(-1)).toBe(screen.getByRole('region', { name: 'Setup' }));
  });

  it('shows the page from the top when the address names no section of it', () => {
    offline();
    const scroll = vi.spyOn(Element.prototype, 'scrollIntoView');
    renderApp('/guide#nothing');

    expect(scroll).not.toHaveBeenCalled();
    expect(screen.getByRole('heading', { level: 1, name: 'Guide' })).toBeVisible();
  });
});

describe('a step with options', () => {
  const clarify = () => rowOf('Workflow steps', 'Clarify the idea');

  it('shows the first way, and a choice swaps the command and the hint', async () => {
    offline();
    renderApp('/guide');
    const step = clarify();
    expect(step.getByText('/nullradix:grill')).toBeVisible();
    expect(step.getByText(/Rounds of questions with a recommendation each/)).toBeVisible();
    expect(step.queryByText('/nullradix:wayfinder')).not.toBeInTheDocument();

    await userEvent.click(step.getByRole('radio', { name: 'Wayfinder' }));

    expect(step.getByText('/nullradix:wayfinder')).toBeVisible();
    expect(step.getByText(/the goal and the open questions live in a map/)).toBeVisible();
    expect(step.queryByText('/nullradix:grill')).not.toBeInTheDocument();
    expect(step.queryByText(/Rounds of questions with a recommendation each/)).toBeNull();
    expect(step.getByText(/Claude asks you in rounds/)).toBeVisible();
  });

  it('names its choices as a group of the step and moves them with the arrow keys', async () => {
    offline();
    renderApp('/guide');
    const step = clarify();
    const ways = step.getByRole('radiogroup', { name: 'Clarify the idea' });
    expect(within(ways).getByRole('radio', { name: 'Grill' })).toBeChecked();

    within(ways).getByRole('radio', { name: 'Grill' }).focus();
    await userEvent.keyboard('{ArrowRight}');

    expect(within(ways).getByRole('radio', { name: 'Wayfinder' })).toBeChecked();
    expect(step.getByText('/nullradix:wayfinder')).toBeVisible();
  });

  it('shows a place instead of a command where an option names one', async () => {
    offline();
    renderApp('/guide');
    const build = rowOf('Workflow steps', 'Build');
    expect(build.getByText('/nullradix:implement')).toBeVisible();

    await userEvent.click(build.getByRole('radio', { name: 'Run from the board' }));

    expect(build.getByText('Board, move a planned ticket into In progress')).toBeVisible();
    expect(build.queryByText('/nullradix:implement')).not.toBeInTheDocument();
    expect(build.queryByRole('button', { name: 'Copy' })).not.toBeInTheDocument();
  });
});

describe('the steps and the copy buttons', () => {
  it('copy the command of the chosen way, and describe the button by it', async () => {
    offline();
    const user = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined);
    renderApp('/guide');
    const start = rowOf('Setup steps', 'Start NULLRADIX');

    await user.click(start.getByRole('radio', { name: 'Daemon only' }));
    const copy = start.getByRole('button', { name: 'Copy' });
    expect(copy).toHaveAccessibleDescription('nullradix serve');
    await user.click(copy);

    expect(write).toHaveBeenCalledWith('nullradix serve');
  });

  it('write backtick parts as code', () => {
    offline();
    renderApp('/guide');
    const faq = screen.getByRole('region', { name: 'FAQ' });
    const answer = within(faq).getByText(/It names the first missing point/);
    expect(within(answer).getByText('nullradix dispatcher status').tagName).toBe('CODE');
  });
});
