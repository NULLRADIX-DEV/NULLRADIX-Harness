import type { DocTicket, SpecProgress } from '../features/docs/progress/queries';
import type { DocFile, DocItem, DocSection, DocSource } from '../features/docs/queries';
import { BOARD_ID, PROJECT_ID, board } from './boardServer';
import { fakeApi, json, problem, type Handler } from './fakeApi';

export { BOARD_ID, PROJECT_ID };

export const SIDE_BOARD_ID = '0190a0b0-0000-7000-8000-0000000000b2';

export const LIST = `/api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/docs`;
export const FILE = `${LIST}/file`;
export const TICKETS = `${LIST}/tickets`;
export const PROGRESS = `/api/v1/projects/${PROJECT_ID}/spec-progress`;

export const READY: DocSource = { state: 'ready', root: '/work/arches', repositoryName: 'arches' };

export function doc(path: string, overrides: Partial<DocItem> = {}): DocItem {
  const name = path.split('/').at(-1) ?? path;
  const group = path.includes('/plans/')
    ? 'plan'
    : path.includes('/adr/')
      ? 'adr'
      : path.includes('/clarification/')
        ? 'map'
        : path === 'GLOSSARY.md'
          ? 'glossary'
          : 'spec';
  return {
    path,
    title: name.replace(/\.md$/, ''),
    group,
    editable: group === 'spec' || group === 'plan' || group === 'map',
    modifiedAt: 1000,
    size: 100,
    specNames: [],
    tooLarge: false,
    topic: name.replace(/\.md$/, ''),
    ...overrides,
  };
}

export function progressRow(spec: string, overrides: Partial<SpecProgress> = {}): SpecProgress {
  return {
    spec,
    total: 0,
    done: 0,
    blocked: 0,
    waiting: 0,
    inProgress: 0,
    open: 0,
    notNeeded: 0,
    ...overrides,
  };
}

export function docTicket(number: number, overrides: Partial<DocTicket> = {}): DocTicket {
  return {
    key: `ARC-${String(number).padStart(4, '0')}`,
    title: `Ticket ${String(number)}`,
    status: 'planned',
    column: 'planned',
    ...overrides,
  };
}

// The headings of a text outside fences, as the daemon counts them.
export function sectionsOf(content: string): DocSection[] {
  const lines = content.split('\n');
  const heads: { heading: string; level: number; line: number }[] = [];
  let fence: string | null = null;
  for (const [index, text] of lines.entries()) {
    const mark = /^(`{3,}|~{3,})/.exec(text)?.[1];
    if (mark !== undefined) {
      if (fence === null) fence = mark;
      else if (mark.startsWith(fence.slice(0, 1)) && mark.length >= fence.length) fence = null;
      continue;
    }
    const found = fence === null ? /^(#{1,6})\s+(.*)$/.exec(text) : null;
    if (found?.[1] !== undefined && found[2] !== undefined) {
      heads.push({ heading: found[2], level: found[1].length, line: index + 1 });
    }
  }
  return heads.map((head, at) => {
    const next = heads.slice(at + 1).find((other) => other.level <= head.level);
    return {
      heading: head.heading,
      level: head.level,
      startLine: head.line,
      endLine: next === undefined ? lines.length : next.line - 1,
    };
  });
}

export function file(path: string, content: string, overrides: Partial<DocFile> = {}): DocFile {
  const item = doc(path);
  return {
    path,
    title: item.title,
    group: item.group,
    editable: item.editable,
    content,
    hash: 'a'.repeat(64),
    sections: sectionsOf(content),
    modifiedAt: item.modifiedAt,
    ...overrides,
  };
}

export interface DocsState {
  source: DocSource;
  items: DocItem[];
  truncated: boolean;
  files: Map<string, DocFile>;
  // spec progress of the project, and the tickets of a document by its path
  progress: SpecProgress[];
  tickets: Map<string, { items: DocTicket[]; truncated?: boolean }>;
}

// Daemon with a project, two boards and the docs routes of the first board.
export function docsServer(initial: Partial<DocsState> = {}, routes: Record<string, Handler> = {}) {
  const state: DocsState = {
    source: READY,
    items: [],
    truncated: false,
    files: new Map(),
    progress: [],
    tickets: new Map(),
    ...initial,
  };
  const api = fakeApi({
    'GET /api/v1/projects': () =>
      json(200, {
        items: [
          { id: PROJECT_ID, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
        ],
      }),
    'GET /api/v1/boards': () =>
      json(200, { items: [board(), board({ id: SIDE_BOARD_ID, name: 'Side' })] }),
    [`GET ${LIST}`]: () =>
      json(200, { source: state.source, items: state.items, truncated: state.truncated }),
    [`GET ${FILE}`]: (request) => {
      const path = new URL(request.url).searchParams.get('path') ?? '';
      const found = state.files.get(path);
      return found === undefined
        ? problem(404, 'doc-not-found', 'not a document of this board')
        : json(200, found);
    },
    [`GET ${PROGRESS}`]: () => json(200, { items: state.progress }),
    [`GET ${TICKETS}`]: (request) => {
      const path = new URL(request.url).searchParams.get('path') ?? '';
      if (!state.items.some((item) => item.path === path)) {
        return problem(404, 'doc-not-found', 'not a document of this board');
      }
      const found = state.tickets.get(path);
      return json(200, { items: found?.items ?? [], truncated: found?.truncated ?? false });
    },
    [`GET ${LIST}/comments`]: () => json(200, { items: [], truncated: false, unreadable: [] }),
    ...routes,
  });
  return { ...api, state };
}
