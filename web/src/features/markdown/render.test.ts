import { marked } from 'marked';
import { describe, expect, it, vi } from 'vitest';
import { renderMarkdown, taskMarks, toggleMark, type Work } from './render';
import { refBefore, suggestTickets, ticketKey } from './ticketRefs';

function dom(source: string): HTMLElement {
  const root = document.createElement('div');
  root.innerHTML = renderMarkdown(source)
    .parts.map((part) => (part.kind === 'html' ? part.html : `<figure>${part.source}</figure>`))
    .join('');
  return root;
}

function boxes(source: string): HTMLInputElement[] {
  return Array.from(dom(source).querySelectorAll<HTMLInputElement>('input[data-task]'));
}

// Every box ticked through its mark, then the text compared with the expected one.
function tickAll(source: string): string {
  const { marks } = renderMarkdown(source);
  return (marks ?? []).reduce((text, mark) => toggleMark(text, mark), source);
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
    expect(root.querySelector('pre code')?.getAttribute('class')).toBe('language-ts');
  });

  it('splits mermaid blocks out as diagrams of their own', () => {
    const { parts } = renderMarkdown('Before\n\n```mermaid\ngraph TD; A-->B\n```\n\nAfter');
    expect(parts.map((part) => part.kind)).toEqual(['html', 'mermaid', 'html']);
    expect(parts[1]).toEqual({ kind: 'mermaid', source: 'graph TD; A-->B' });
  });

  it('links ticket keys that start a word, but not inside code or link text', () => {
    const root = dom(
      'See #ARC-12 and (#OPS1-0007).\n\n`#ARC-3` [about #ARC-4](https://x.example) #arc-5 #A-1 #ARC-6x word#ARC-7 \u00e9#ARC-8',
    );
    const links = Array.from(root.querySelectorAll('a[data-ticket]'));
    expect(links.map((link) => [link.textContent, link.getAttribute('href')])).toEqual([
      ['#ARC-12', '/board?ticket=ARC-0012'],
      ['#OPS1-0007', '/board?ticket=OPS1-0007'],
    ]);
    expect(links.every((link) => link.classList.contains('md-ticket'))).toBe(true);
    expect(root.querySelector('code')?.textContent).toBe('#ARC-3');
  });
});

describe('ticket links after a word', () => {
  it('links no key glued to a one-letter word or an inline element', () => {
    for (const text of ['x#ARC-1', '\u00e9#ARC-8', '**b**c#ARC-2', '`c`d#ARC-3', 'say x#ARC-4']) {
      expect(dom(text).querySelector('a[data-ticket]'), text).toBeNull();
    }
  });

  it('still links a key after a space, a bracket or an inline element', () => {
    const root = dom('#ARC-1 (#ARC-2) **b**#ARC-3 `c` #ARC-4');
    const links = Array.from(root.querySelectorAll('a[data-ticket]'));
    expect(links.map((link) => link.textContent)).toEqual(['#ARC-1', '#ARC-2', '#ARC-3', '#ARC-4']);
  });
});

describe('task boxes', () => {
  it('maps every box to its line, nested, quoted, numbered and after CR LF', () => {
    const text =
      'intro\r\n\r\n- [ ] write\r\n  - [x] nested\r\n> - [ ] quoted\r\n\r\n1. [X] number\r\n-\r\n  - [ ] late';
    const { marks } = renderMarkdown(text);
    expect(marks?.map((mark) => text[mark])).toEqual([' ', 'x', ' ', 'X', ' ']);
    expect(tickAll(text)).toBe(
      'intro\r\n\r\n- [x] write\r\n  - [ ] nested\r\n> - [x] quoted\r\n\r\n1. [ ] number\r\n-\r\n  - [x] late',
    );
    expect(boxes(text).map((box) => box.dataset['task'])).toEqual(['0', '1', '2', '3', '4']);
  });

  it('skips lines that only look like tasks in code, fences and HTML', () => {
    const text = '    - [ ] indented code\n\n```\n- [ ] fenced\n```\n\n- [ ]\n- [ ] real';
    const { marks } = renderMarkdown(text);
    expect(marks).toEqual([text.indexOf('[ ] real') + 1]);
  });

  it('never ticks another line when a fence info string holds a backtick', () => {
    // a backtick fence with a backtick in its info string is no fence for marked
    const text = '    - [ ] code\n\n``` a`b\n- [ ] first\n```\n\n- [ ] second';
    // the closing fence opens a block instead: only `first` is a box
    expect(boxes(text)).toHaveLength(1);
    expect(tickAll(text)).toBe(text.replace('- [ ] first', '- [x] first'));
  });

  it('gives raw HTML boxes no task number and keeps them locked', () => {
    const text = '<input type="checkbox" data-task="0">\n\n- [ ] real';
    const all = Array.from(dom(text).querySelectorAll<HTMLInputElement>('input'));
    expect(all.map((box) => box.dataset['task'] ?? null)).toEqual([null, '0']);
    expect(all.every((box) => box.disabled)).toBe(true);
    expect(tickAll(text)).toBe('<input type="checkbox" data-task="0">\n\n- [x] real');
  });

  it('finds a box behind many quote marks', () => {
    const quote = `${'> '.repeat(40)}x`;
    const task = `${'> '.repeat(40)}- [ ] y`;
    expect(renderMarkdown(`${quote}\n\n${task}`).marks).toHaveLength(1);
  });

  it('reads each character a fixed number of times, however long the list', () => {
    const source = Array.from({ length: 5000 }, (_, index) => `- [ ] item ${String(index)}`).join(
      '\n',
    );
    const work: Work = { scanned: 0 };
    expect(taskMarks(source, marked.lexer(source), work)).toHaveLength(5000);
    // counting from the list start for every item read about 2500 times the text
    expect(work.scanned).toBeLessThanOrEqual(4 * source.length);
  });

  it('works where the page has no crypto.randomUUID', () => {
    const real = crypto;
    vi.stubGlobal('crypto', {
      getRandomValues: (bytes: Uint8Array<ArrayBuffer>) => real.getRandomValues(bytes),
    });
    try {
      expect(boxes('- [ ] plain http')).toHaveLength(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('shows text nested too deep for marked as plain text', () => {
    const text = `${'> '.repeat(5000)}<b>deep</b>`;
    const { parts, marks } = renderMarkdown(text);
    expect(marks).toBeNull();
    expect(parts).toHaveLength(1);
    const root = dom(text);
    expect(root.querySelector('b')).toBeNull();
    expect(root.textContent).toBe(text);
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
