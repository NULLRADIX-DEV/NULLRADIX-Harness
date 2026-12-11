import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  COMMENT_HIGHLIGHT,
  CURRENT_HIGHLIGHT,
  clearCurrent,
  locatePassage,
  markPassages,
  showPassage,
} from './highlights';

let mounted: HTMLElement | null = null;

function page(html: string): { root: HTMLElement; headings: HTMLElement[] } {
  mounted?.remove();
  const root = document.createElement('div');
  root.innerHTML = html;
  document.body.append(root);
  mounted = root;
  return {
    root,
    headings: Array.from(root.querySelectorAll<HTMLElement>('h1, h2, h3, h4, h5, h6')),
  };
}

function find(html: string, quote: string, heading: string | null = null): Range | null {
  const { root, headings } = page(html);
  return locatePassage(root, headings, { quote, heading });
}

afterEach(() => {
  mounted?.remove();
  mounted = null;
  vi.unstubAllGlobals();
});

describe('locatePassage', () => {
  it('finds a quote that runs across inline formatting', () => {
    const range = find(
      '<p>Sign <strong>in</strong> with a <code>token</code>.</p>',
      'Sign in with a token.',
    );
    expect(range?.toString()).toBe('Sign in with a token.');
  });

  it('finds a quote whose white space differs from the text', () => {
    const range = find('<p>Sign   in\n  now</p>', 'Sign\nin now');
    expect(range?.toString()).toBe('Sign   in\n  now');
  });

  it('reads a break between blocks, lines and list items as one space', () => {
    const blocks = find('<p>One</p><p>Two</p>', 'One Two');
    expect(blocks?.startContainer.textContent).toBe('One');
    expect(blocks?.endContainer.textContent).toBe('Two');
    expect(find('<p>One<br>Two</p>', 'One Two')).not.toBeNull();
    expect(find('<ul><li>One</li><li>Two</li></ul>', 'One Two')).not.toBeNull();
  });

  it('does not join the text of two blocks without a break in the quote', () => {
    expect(find('<p>One</p><p>Two</p>', 'OneTwo')).toBeNull();
  });

  it('prefers the first hit under its own heading over an earlier one elsewhere', () => {
    const html =
      '<h2>A</h2><p>Same text.</p><h2>B</h2><p>Same text.</p><h2>C</h2><p>Same text.</p>';
    const range = find(html, 'Same text.', 'B');
    const under = range?.startContainer.parentElement?.previousElementSibling;
    expect(under?.textContent).toBe('B');
  });

  it('matches the heading without its Markdown marks', () => {
    const html = '<h2>A</h2><p>Same text.</p><h2>The <code>b</code> part</h2><p>Same text.</p>';
    const range = find(html, 'Same text.', 'The `b` part');
    expect(range?.startContainer.parentElement?.previousElementSibling?.textContent).toBe(
      'The b part',
    );
  });

  it('takes the first hit in the document when the heading has none or is not known', () => {
    const html = '<h2>A</h2><p>Same text.</p><h2>B</h2><p>Other.</p>';
    expect(
      find(html, 'Same text.', 'B')?.startContainer.parentElement?.previousElementSibling,
    ).toBe(mounted?.querySelector('h2'));
    expect(find(html, 'Same text.', 'Gone')?.toString()).toBe('Same text.');
    expect(find(html, 'Same text.', null)?.toString()).toBe('Same text.');
  });

  it('gives nothing for a quote that is not there, an empty quote or text inside a diagram', () => {
    expect(find('<p>Sign in.</p>', 'Sign out.')).toBeNull();
    expect(find('<p>Sign in.</p>', '   ')).toBeNull();
    expect(find('<svg><text>Hidden</text></svg><p>Shown</p>', 'Hidden')).toBeNull();
  });
});

class FakeHighlight {
  ranges: Range[];
  priority = 0;
  constructor(...ranges: Range[]) {
    this.ranges = ranges;
  }
}

function stubHighlights(): Map<string, FakeHighlight> {
  const registry = new Map<string, FakeHighlight>();
  vi.stubGlobal('CSS', { highlights: registry });
  vi.stubGlobal('Highlight', FakeHighlight);
  return registry;
}

describe('markPassages', () => {
  const html = '<h2>A</h2><p>First passage.</p><p>Second passage.</p>';

  it('marks every passage it finds and takes the marks away again', () => {
    const registry = stubHighlights();
    const { root, headings } = page(html);
    const clear = markPassages(root, headings, [
      { quote: 'First passage.' },
      { quote: 'Second passage.' },
      { quote: 'Gone.' },
    ]);
    expect(registry.get(COMMENT_HIGHLIGHT)?.ranges.map((range) => range.toString())).toEqual([
      'First passage.',
      'Second passage.',
    ]);
    clear();
    expect(registry.has(COMMENT_HIGHLIGHT)).toBe(false);
  });

  it('leaves the page alone where the browser has no highlight API', () => {
    const { root, headings } = page(html);
    expect(() => {
      markPassages(root, headings, [{ quote: 'First passage.' }])();
    }).not.toThrow();
  });
});

describe('showPassage', () => {
  it('scrolls to the passage and marks it above the others', () => {
    const registry = stubHighlights();
    const scroll = vi.fn();
    const { root, headings } = page('<p>Look here.</p>');
    const target = root.querySelector('p');
    if (target === null) throw new Error('no paragraph');
    target.scrollIntoView = scroll;
    const range = locatePassage(root, headings, { quote: 'Look here.' });
    if (range === null) throw new Error('no range');
    showPassage(range);
    expect(scroll).toHaveBeenCalledWith({ block: 'center' });
    expect(registry.get(CURRENT_HIGHLIGHT)?.priority).toBe(1);
    clearCurrent();
    expect(registry.has(CURRENT_HIGHLIGHT)).toBe(false);
  });
});
