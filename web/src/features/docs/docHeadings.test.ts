import { describe, expect, it } from 'vitest';
import { headingFor, headingLabel, markHeadings, markedHeadings } from './docHeadings';
import type { DocSection } from './queries';

function section(heading: string, level = 2): DocSection {
  return { heading, level, startLine: 1, endLine: 1 };
}

function root(html: string): HTMLElement {
  const element = document.createElement('div');
  element.innerHTML = html;
  return element;
}

describe('markHeadings', () => {
  it('numbers every heading of every level in the order they stand', () => {
    const body = root('<h1>One</h1><p>x</p><div><h3>Two</h3></div><h2>Three</h2>');
    markHeadings(body);
    expect(markedHeadings(body).map((heading) => heading.dataset['section'])).toEqual([
      '0',
      '1',
      '2',
    ]);
    expect(markedHeadings(body).map((heading) => heading.textContent)).toEqual([
      'One',
      'Two',
      'Three',
    ]);
  });

  it('leaves other elements unmarked', () => {
    const body = root('<p>text</p><h2>Only</h2>');
    markHeadings(body);
    expect(body.querySelector('p')?.hasAttribute('data-section')).toBe(false);
  });
});

describe('headingFor', () => {
  const body = root('<h2>Intro</h2><h2>Rules</h2><h2>Rules</h2>');
  markHeadings(body);
  const headings = markedHeadings(body);

  it('takes the heading at the same position when the counts agree', () => {
    const sections = [section('Intro'), section('Rules'), section('Rules')];
    expect(headingFor(headings, sections, 2)).toBe(headings[2]);
  });

  it('matches by text when the counts differ, the same text in the same turn', () => {
    // a heading the server counts but the page does not draw, such as one in a quote
    const sections = [section('Hidden'), section('Intro'), section('Rules'), section('Rules')];
    expect(headingFor(headings, sections, 1)).toBe(headings[0]);
    expect(headingFor(headings, sections, 2)).toBe(headings[1]);
    expect(headingFor(headings, sections, 3)).toBe(headings[2]);
  });

  it('finds nothing for a text the page does not show', () => {
    const sections = [section('Hidden'), section('Intro')];
    expect(headingFor(headings, sections, 0)).toBeNull();
    expect(headingFor(headings, sections, 5)).toBeNull();
  });

  it('ignores emphasis and code marks when it matches by text', () => {
    const marked = root('<h2>The <code>x</code> and <strong>y</strong></h2>');
    markHeadings(marked);
    const sections = [section('Other'), section('The `x` and **y**')];
    expect(headingFor(markedHeadings(marked), sections, 1)).toBe(markedHeadings(marked)[0]);
  });
});

describe('headingLabel', () => {
  it('drops emphasis and code marks', () => {
    expect(headingLabel('The `x` and **y**')).toBe('The x and y');
  });
});
