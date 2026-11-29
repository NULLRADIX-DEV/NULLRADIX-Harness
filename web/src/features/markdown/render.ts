import {
  Marked,
  type Token,
  type TokenizerExtension,
  type RendererExtension,
  type Tokens,
} from 'marked';
import { sanitizeHtml } from './sanitize';
import { TICKET_REF, ticketHref, ticketKey } from './ticketRefs';

export type Part =
  { kind: 'html'; html: string; tasks: number } | { kind: 'mermaid'; source: string };

interface TicketRefToken extends Tokens.Generic {
  type: 'ticketRef';
  raw: string;
  key: string;
}

function escape(text: string): string {
  return text.replace(/[&<>"']/g, (letter) => `&#${String(letter.charCodeAt(0))};`);
}

const ticketRef: TokenizerExtension & RendererExtension = {
  name: 'ticketRef',
  level: 'inline',
  start(source) {
    const at = source.search(/#[A-Z]/);
    return at < 0 ? undefined : at;
  },
  tokenizer(source) {
    // a link inside link text would break the outer link
    if (this.lexer.state.inLink) return undefined;
    const found = TICKET_REF.exec(source);
    if (!found) return undefined;
    const [raw, project = '', number = ''] = found;
    return { type: 'ticketRef', raw, key: ticketKey(project, number) } satisfies TicketRefToken;
  },
  renderer(token) {
    const { key, raw } = token as TicketRefToken;
    return `<a href="${escape(ticketHref(key))}" data-ticket="${escape(key)}" class="md-ticket">${escape(raw)}</a>`;
  },
};

// Boxes are numbered across the whole text; the count restarts with every render.
let boxes = 0;

const marked = new Marked({ gfm: true, async: false });
marked.use({
  extensions: [ticketRef],
  renderer: {
    checkbox({ checked }) {
      const index = boxes++;
      return `<input type="checkbox" data-task="${String(index)}"${checked ? ' checked' : ''} disabled> `;
    },
  },
});

function isMermaid(token: Token): token is Tokens.Code {
  return token.type === 'code' && (token as Tokens.Code).lang?.trim().toLowerCase() === 'mermaid';
}

// Markdown as sanitized HTML pieces; code blocks in `mermaid` become diagrams of their own.
export function renderMarkdown(source: string): Part[] {
  boxes = 0;
  const tokens = marked.lexer(source);
  const parts: Part[] = [];
  let buffer: Token[] = [];
  const flush = () => {
    if (buffer.length === 0) return;
    const before = boxes;
    const chunk = Object.assign([...buffer], { links: tokens.links });
    const html = marked.parser(chunk);
    parts.push({ kind: 'html', html: sanitizeHtml(html), tasks: boxes - before });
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
  return parts;
}
