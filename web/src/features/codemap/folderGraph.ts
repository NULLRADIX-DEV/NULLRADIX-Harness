import { findNode } from '../graph/find';
import type { DrawnEdge } from '../graph/view';
import type { CodeGraph, CodeGraphNode } from './queries';

const PATH_CHARS = 26;
// A path has at most 1000 characters, each at most two UTF-16 units of an input length.
export const FOLDER_SEARCH_MAX = 2 * 1000;
const ROOT = '.';
// the widest edge look: references double from one look to the next
export const WIDTH_LOOKS = 5;

// Characters as a person counts them; a cut never splits a surrogate pair.
export function charCount(text: string): number {
  return Array.from(text).length;
}

// The last `count` characters of `text`.
export function lastChars(text: string, count: number): string {
  return Array.from(text).slice(-count).join('');
}

// The folder as a box shows it: the last segments stay, the front gives way.
export function shortFolder(folder: string): string {
  if (folder === ROOT) return '. (root)';
  if (charCount(folder) <= PATH_CHARS) return folder;
  const room = PATH_CHARS - '.../'.length;
  const kept: string[] = [];
  let length = 0;
  for (const segment of folder.split('/').reverse()) {
    const next = length + charCount(segment) + (kept.length > 0 ? 1 : 0);
    if (next > room) break;
    kept.unshift(segment);
    length = next;
  }
  if (kept.length === 0) return `...${lastChars(folder, PATH_CHARS - '...'.length)}`;
  return `.../${kept.join('/')}`;
}

// Edge width grows with the references, one look per doubling and no further than the last.
export function widthLook(references: number): string {
  const doublings = Math.floor(Math.log2(Math.max(1, references)));
  return `is-w${String(Math.min(WIDTH_LOOKS, 1 + doublings))}`;
}

// Edges as the canvas draws them; the dashed ones are those closing a reference cycle.
export function drawnEdges(graph: CodeGraph): DrawnEdge[] {
  return [
    ...graph.edges.map((edge) => ({
      from: edge.from,
      to: edge.to,
      kind: 'normal' as const,
      look: widthLook(edge.references),
    })),
    ...graph.cycleEdges.map((edge) => ({
      from: edge.from,
      to: edge.to,
      kind: 'cycle' as const,
      look: widthLook(edge.references),
    })),
  ];
}

// The folder a search means: the exact path, then the end of a path, then the start, then any part.
export function findFolder(nodes: readonly CodeGraphNode[], query: string): string | null {
  const folders = nodes.map((node) => node.folder);
  return findNode(folders, folders, query, ['/']);
}
