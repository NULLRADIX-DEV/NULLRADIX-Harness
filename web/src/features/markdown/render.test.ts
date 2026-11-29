import { describe, expect, it } from 'vitest';
import { renderMarkdown } from './render';
import { taskMarks, toggleTask } from './tasks';
import { refBefore, suggestTickets, ticketKey } from './ticketRefs';

function dom(source: string): HTMLElement {
  const root = document.createElement('div');
  root.innerHTML = renderMarkdown(source)
    .map((part) => (part.kind === 'html' ? part.html : `<figure>${part.source}</figure>`))
    .join('');
  return root;
}

describe('renderMarkdown', () => {
  it('renders headings, emphasis, lists, tables and code as legacy did', () => {
    const root = dom(
      '## Goal\n\nSome **bold** and `code`.\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```ts\nconst x = 1;\n```',
    );
    expect(root.querySelector('h2')?.textContent).toBe('Goal');
    expect(root.querySelector('strong')?.textContent).toBe('bold');
    expect(root.querySelectorAll('li')).toHaveLength(2);
    expect(root.querySelectorAll('td')).toHaveLength(2);
    expect(root.querySelector('pre code')?.textContent).toBe('const x = 1;\n');
  });

  it('splits mermaid blocks out as diagrams of their own', () => {
    const parts = renderMarkdown('Before\n\n```mermaid\ngraph TD; A-->B\n```\n\nAfter');
    expect(parts.map((part) => part.kind)).toEqual(['html', 'mermaid', 'html']);
    expect(parts[1]).toEqual({ kind: 'mermaid', source: 'graph TD; A-->B' });
  });

  it('links ticket keys to the board but not inside code or link text', () => {
    const root = dom(
      'See #ARC-12 and #OPS1-0007.\n\n`#ARC-3` [about #ARC-4](https://x.example) #arc-5 #A-1 #ARC-6x',
    );
    const links = Array.from(root.querySelectorAll('a[data-ticket]'));
    expect(links.map((link) => [link.textContent, link.getAttribute('href')])).toEqual([
      ['#ARC-12', '/board?ticket=ARC-0012'],
      ['#OPS1-0007', '/board?ticket=OPS1-0007'],
    ]);
    expect(root.querySelector('code')?.textContent).toBe('#ARC-3');
  });

  it('numbers task boxes across the whole text, also around a diagram', () => {
    const parts = renderMarkdown(
      '- [ ] one\n- [x] two\n\n```mermaid\ngraph TD\n```\n\n- [ ] three',
    );
    const tasks = parts.map((part) => (part.kind === 'html' ? part.tasks : 0));
    expect(tasks).toEqual([2, 0, 1]);
    const root = dom('- [ ] one\n- [x] two');
    const boxes = Array.from(root.querySelectorAll<HTMLInputElement>('input[data-task]'));
    expect(boxes.map((box) => [box.dataset['task'], box.checked, box.disabled])).toEqual([
      ['0', false, true],
      ['1', true, true],
    ]);
  });
});

describe('tasks', () => {
  const text =
    '- [ ] write\n  - [x] nested\n1. [X] number\n> - [ ] quoted\n\n```\n- [ ] fenced\n```\n- [ ]\n- [ ] last';

  it('finds every box marked renders, in order, outside fences', () => {
    const marks = taskMarks(text);
    expect(marks.map((mark) => text[mark])).toEqual([' ', 'x', 'X', ' ', ' ']);
    const rendered = renderMarkdown(text).reduce(
      (sum, part) => sum + (part.kind === 'html' ? part.tasks : 0),
      0,
    );
    expect(rendered).toBe(marks.length);
  });

  it('ticks and clears a box and leaves the rest of the text alone', () => {
    const ticked = toggleTask(text, 0);
    expect(ticked).toBe(text.replace('- [ ] write', '- [x] write'));
    expect(toggleTask(ticked ?? '', 0)).toBe(text);
    expect(toggleTask(text, 2)).toBe(text.replace('1. [X] number', '1. [ ] number'));
    expect(toggleTask(text, 4)).toBe(text.replace('- [ ] last', '- [x] last'));
    expect(toggleTask(text, 5)).toBeNull();
  });

  it('closes a fence only with the same marker', () => {
    const fenced = '~~~\n```\n- [ ] inside\n~~~\n- [ ] outside';
    expect(taskMarks(fenced)).toEqual([fenced.indexOf('[ ] outside') + 1]);
  });
});

describe('ticket references', () => {
  it('pads numbers to four digits', () => {
    expect(ticketKey('ARC', '12')).toBe('ARC-0012');
    expect(ticketKey('ARC', '0012')).toBe('ARC-0012');
    expect(ticketKey('ARC', '12345')).toBe('ARC-12345');
  });

  it('reads the reference typed before the caret', () => {
    expect(refBefore('see #AR', 7)).toEqual({ start: 4, query: 'AR' });
    expect(refBefore('#ARC-1', 6)).toEqual({ start: 0, query: 'ARC-1' });
    expect(refBefore('(#arc', 5)).toEqual({ start: 1, query: 'arc' });
    expect(refBefore('a#ARC', 5)).toBeNull();
    expect(refBefore('# Heading', 9)).toBeNull();
    expect(refBefore('#ARC more', 9)).toBeNull();
  });

  it('suggests keys first, then titles, at most eight', () => {
    const tickets = [
      { key: 'ARC-0012', title: 'Login page' },
      { key: 'ARC-0001', title: 'Board' },
      { key: 'OPS-0003', title: 'Arc lamp' },
      ...Array.from({ length: 10 }, (_, index) => ({
        key: `ARC-${String(100 + index).padStart(4, '0')}`,
        title: 'Filler',
      })),
    ];
    expect(suggestTickets(tickets, 'arc-12').map((ticket) => ticket.key)).toEqual(['ARC-0012']);
    expect(suggestTickets(tickets, 'ARC-0012').map((ticket) => ticket.key)).toEqual(['ARC-0012']);
    expect(suggestTickets(tickets, 'login').map((ticket) => ticket.key)).toEqual(['ARC-0012']);
    const arc = suggestTickets(tickets, 'arc');
    expect(arc).toHaveLength(8);
    expect(arc.map((ticket) => ticket.key)).not.toContain('OPS-0003');
    expect(suggestTickets(tickets, 'lamp').map((ticket) => ticket.key)).toEqual(['OPS-0003']);
  });
});
