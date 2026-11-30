import {
  Marked,
  type Token,
  type TokenizerExtension,
  type RendererExtension,
  type Tokens,
} from 'marked';
import { OWN_ATTRIBUTE, sanitizeHtml } from './sanitize';
import { randomId } from '../../shared/lib/randomId';
import { TICKET_REF, ticketHref, ticketKey } from './ticketRefs';

type Part = { kind: 'html'; html: string } | { kind: 'mermaid'; source: string };

export interface Rendered {
  parts: Part[];
  // offset of the mark inside each task box in document order; null keeps every box read-only
  marks: number[] | null;
}

interface TicketRefToken extends Tokens.Generic {
  type: 'ticketRef';
  raw: string;
  key: string;
}

function escape(text: string): string {
  return text.replace(/[&<>"']/g, (letter) => `&#${String(letter.charCodeAt(0))};`);
}

// A `#` after a letter or digit is part of a word, such as `x#ARC-3`.
const REF_START = /(?<![\p{L}\p{N}_])#[A-Z]/u;
const WORD_END = /[\p{L}\p{N}_]$/u;

function ticketRef(nonce: string): TokenizerExtension & RendererExtension {
  return {
    name: 'ticketRef',
    level: 'inline',
    start(source) {
      const at = source.search(REF_START);
      return at < 0 ? undefined : at;
    },
    tokenizer(source, tokens) {
      // a link inside link text would break the outer link
      if (this.lexer.state.inLink) return undefined;
      // marked hands start() the text after a first letter: the word before shows in the tokens
      if (WORD_END.test(tokens.at(-1)?.raw ?? '')) return undefined;
      const found = TICKET_REF.exec(source);
      if (!found) return undefined;
      const [raw, project = '', number = ''] = found;
      return { type: 'ticketRef', raw, key: ticketKey(project, number) } satisfies TicketRefToken;
    },
    renderer(token) {
      const { key, raw } = token as TicketRefToken;
      return `<a href="${escape(ticketHref(key))}" data-ticket="${escape(key)}" class="md-ticket" ${OWN_ATTRIBUTE}="${nonce}">${escape(raw)}</a>`;
    },
  };
}

function isMermaid(token: Token): token is Tokens.Code {
  return token.type === 'code' && (token as Tokens.Code).lang?.trim().toLowerCase() === 'mermaid';
}

interface TaskItem {
  line: number;
  checked: boolean;
  text: string;
}

// Characters read while counting lines; each one is read once per nesting level.
export interface Work {
  scanned: number;
}

function newlines(text: string, from: number, to: number, work: Work): number {
  let count = 0;
  for (let at = from; at < to; at += 1) if (text.charCodeAt(at) === 10) count += 1;
  work.scanned += to - from;
  return count;
}

function firstLine(text: string): string {
  const end = text.indexOf('\n');
  return end < 0 ? text : text.slice(0, end);
}

// Children keep every line of their container: lines count down the token tree.
function collectTasks(
  tokens: readonly Token[],
  first: number,
  tasks: TaskItem[],
  work: Work,
): boolean {
  let line = first;
  for (const token of tokens) {
    if (token.type === 'list') {
      const list = token as Tokens.List;
      let cursor = 0;
      let itemLine = line;
      for (const item of list.items) {
        const at = list.raw.indexOf(item.raw, cursor);
        if (at < 0) return false;
        // the count goes on from the end of the item before
        itemLine += newlines(list.raw, cursor, at, work);
        if (item.task) {
          tasks.push({
            line: itemLine,
            checked: item.checked === true,
            text: firstLine(item.text),
          });
        }
        if (!collectTasks(item.tokens, itemLine, tasks, work)) return false;
        cursor = at + item.raw.length;
        itemLine += newlines(list.raw, at, cursor, work);
      }
    } else if (
      token.type === 'blockquote' &&
      !collectTasks((token as Tokens.Blockquote).tokens, line, tasks, work)
    ) {
      return false;
    }
    line += newlines(token.raw, 0, token.raw.length, work);
  }
  return true;
}

// Quote marks and list markers before the box, matched in one pass without backtracking.
const BOX = /^[ \t>]*(?:(?:[-*+]|\d{1,9}[.)])[ \t]+)+\[([ xX])\]/;

// Where each task box sits in the source; null unless every box is found on its own line.
export function taskMarks(
  source: string,
  tokens: readonly Token[],
  work: Work = { scanned: 0 },
): number[] | null {
  const tasks: TaskItem[] = [];
  if (!collectTasks(tokens, 0, tasks, work)) return null;
  // marked reads CR LF and CR as LF; the source keeps them
  const lines: { start: number; text: string }[] = [];
  const pattern = /\r\n|\r|\n/g;
  let start = 0;
  for (const found of source.matchAll(pattern)) {
    lines.push({ start, text: source.slice(start, found.index) });
    start = found.index + found[0].length;
  }
  lines.push({ start, text: source.slice(start) });
  const marks: number[] = [];
  for (const task of tasks) {
    const line = lines[task.line];
    const box = line === undefined ? null : BOX.exec(line.text);
    if (line === undefined || box === null) return null;
    const rest = line.text.slice(box[0].length).trim();
    const checked = box[1] !== ' ';
    if (checked !== task.checked || rest !== task.text.trim()) return null;
    marks.push(line.start + box[0].length - 2);
  }
  return marks;
}

// Markdown as sanitized HTML pieces; code blocks in `mermaid` become diagrams of their own.
export function renderMarkdown(source: string): Rendered {
  try {
    return renderTokens(source);
  } catch (error) {
    // marked recurses once per quote or list level; thousands of levels overflow the stack
    if (!(error instanceof RangeError)) throw error;
    const html = `<p class="md-plain">${escape(source)}</p>`;
    return { parts: [{ kind: 'html', html }], marks: null };
  }
}

function renderTokens(source: string): Rendered {
  // marks the elements the renderer made; raw HTML in the text cannot guess it
  const nonce = randomId();
  let boxes = 0;
  const marked = new Marked({ gfm: true, async: false });
  marked.use({
    extensions: [ticketRef(nonce)],
    renderer: {
      checkbox({ checked }) {
        const index = boxes;
        boxes += 1;
        return `<input type="checkbox" data-task="${String(index)}" ${OWN_ATTRIBUTE}="${nonce}"${checked ? ' checked' : ''} disabled> `;
      },
    },
  });
  const tokens = marked.lexer(source);
  const parts: Part[] = [];
  let buffer: Token[] = [];
  const flush = () => {
    if (buffer.length === 0) return;
    const chunk = Object.assign([...buffer], { links: tokens.links });
    parts.push({ kind: 'html', html: sanitizeHtml(marked.parser(chunk), nonce) });
    buffer = [];
  };
  for (const token of tokens) {
    if (isMermaid(token)) {
      flush();
      parts.push({ kind: 'mermaid', source: token.text });
    } else {
      buffer.push(token);
    }
  }
  flush();
  const marks = taskMarks(source, tokens);
  return { parts, marks: marks !== null && marks.length === boxes ? marks : null };
}

// The source with the box at `mark` ticked or cleared.
export function toggleMark(source: string, mark: number): string {
  const next = source[mark] === ' ' ? 'x' : ' ';
  return source.slice(0, mark) + next + source.slice(mark + 1);
}
