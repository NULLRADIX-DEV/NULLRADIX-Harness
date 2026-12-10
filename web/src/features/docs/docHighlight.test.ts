import { afterEach, describe, expect, it, vi } from 'vitest';
import { HIGHLIGHT_NAME, MARKS_MAX, markTerm, termRanges } from './docHighlight';

class FakeHighlight extends Set<Range> {
  constructor(...ranges: Range[]) {
    super(ranges);
  }
}

function page(html: string): HTMLElement {
  const root = document.createElement('div');
  root.innerHTML = html;
  document.body.append(root);
  return root;
}

afterEach(() => {
  document.body.innerHTML = '';
  vi.unstubAllGlobals();
});

describe('termRanges', () => {
  it('stops at the most places a document is marked in', () => {
    const root = page(`<p>${'ab '.repeat(MARKS_MAX + 200)}</p><p>${'ab '.repeat(5)}</p>`);
    expect(termRanges(root, 'ab')).toHaveLength(MARKS_MAX);
  });

  it('has a range for each place in the text and skips diagrams and scripts', () => {
    const root = page(
      '<p>Sign in, then <b>sign</b> in.</p><svg><text>sign</text></svg><script>sign</script>',
    );
    expect(termRanges(root, 'sign').map((range) => range.toString())).toEqual(['Sign', 'sign']);
  });

  it('does not match across elements', () => {
    const root = page('<p>sign <b>in</b></p>');
    expect(termRanges(root, 'sign in')).toEqual([]);
  });
});

describe('markTerm', () => {
  it('registers the highlight and removes it again', () => {
    const highlights = new Map<string, unknown>();
    vi.stubGlobal('CSS', { highlights });
    vi.stubGlobal('Highlight', FakeHighlight);
    const root = page('<p>one two one</p>');
    const { first, clear } = markTerm(root, 'one');
    expect(first?.toString()).toBe('one');
    expect([...((highlights.get(HIGHLIGHT_NAME) as FakeHighlight | undefined) ?? [])]).toHaveLength(
      2,
    );
    clear();
    expect(highlights.has(HIGHLIGHT_NAME)).toBe(false);
  });

  it('still names the first place where the browser cannot highlight', () => {
    vi.stubGlobal('CSS', {});
    const root = page('<p>one two</p>');
    const { first, clear } = markTerm(root, 'two');
    expect(first?.toString()).toBe('two');
    expect(() => {
      clear();
    }).not.toThrow();
  });

  it('marks nothing when the term is not there', () => {
    const highlights = new Map<string, unknown>();
    vi.stubGlobal('CSS', { highlights });
    vi.stubGlobal('Highlight', FakeHighlight);
    const { first } = markTerm(page('<p>one</p>'), 'three');
    expect(first).toBeNull();
    expect(highlights.size).toBe(0);
  });
});
