import type { DocGroup, DocItem } from './queries';

export const GROUPS: readonly DocGroup[] = ['spec', 'plan', 'map', 'glossary', 'adr'];

export const GROUP_LABELS: Readonly<Record<DocGroup, string>> = {
  spec: 'Specs',
  plan: 'Plans',
  map: 'Maps',
  glossary: 'Glossary',
  adr: 'ADRs',
};

export interface FolderNode {
  kind: 'folder';
  id: string;
  label: string;
  children: TreeNode[];
}

export interface FileNode {
  kind: 'file';
  id: string;
  label: string;
  doc: DocItem;
}

export type TreeNode = FolderNode | FileNode;

export interface DocFilter {
  text: string;
  group: DocGroup | null;
}

export const NO_FILTER: DocFilter = { text: '', group: null };

export function isFiltering(filter: DocFilter): boolean {
  return filter.text.trim() !== '' || filter.group !== null;
}

const collator = new Intl.Collator('en', { numeric: true, sensitivity: 'base' });

// Folders before files, then by name with numbers in order: 2 before 10.
function byExplorer(a: TreeNode, b: TreeNode): number {
  if (a.kind !== b.kind) return a.kind === 'folder' ? -1 : 1;
  return collator.compare(a.label, b.label);
}

// A folder holding only one folder is shown as one node, such as `docs/superpowers`.
function fold(folder: FolderNode): FolderNode {
  let node = folder;
  for (;;) {
    const [only, ...rest] = node.children;
    if (only?.kind !== 'folder' || rest.length > 0) break;
    node = { ...only, label: `${node.label}/${only.label}` };
  }
  return { ...node, children: node.children.map(finish).sort(byExplorer) };
}

function finish(node: TreeNode): TreeNode {
  return node.kind === 'folder' ? fold(node) : node;
}

// Folders come from the paths; a folder id is its path, so it stays the same when a sibling comes.
export function buildTree(docs: readonly DocItem[]): TreeNode[] {
  const root: FolderNode = { kind: 'folder', id: '', label: '', children: [] };
  const folders = new Map<string, FolderNode>();
  for (const doc of docs) {
    const parts = doc.path.split('/');
    let here = root;
    for (const [index, part] of parts.slice(0, -1).entries()) {
      const id = `dir:${parts.slice(0, index + 1).join('/')}`;
      let next = folders.get(id);
      if (next === undefined) {
        next = { kind: 'folder', id, label: part, children: [] };
        folders.set(id, next);
        here.children.push(next);
      }
      here = next;
    }
    here.children.push({
      kind: 'file',
      id: `file:${doc.path}`,
      label: parts.at(-1) ?? doc.path,
      doc,
    });
  }
  return root.children.map(finish).sort(byExplorer);
}

// The documents whose file name or title holds the text, in the group when one is chosen.
export function filterDocs(docs: readonly DocItem[], filter: DocFilter): DocItem[] {
  const text = filter.text.trim().toLowerCase();
  return docs.filter((doc) => {
    if (filter.group !== null && doc.group !== filter.group) return false;
    if (text === '') return true;
    const name = doc.path.split('/').at(-1) ?? doc.path;
    return name.toLowerCase().includes(text) || doc.title.toLowerCase().includes(text);
  });
}

// The groups the documents belong to, in a fixed order.
export function groupsOf(docs: readonly DocItem[]): DocGroup[] {
  const present = new Set(docs.map((doc) => doc.group));
  return GROUPS.filter((group) => present.has(group));
}

// The newest change time of the documents in the node.
export function newestIn(node: TreeNode): number {
  return node.kind === 'file'
    ? node.doc.modifiedAt
    : node.children.reduce((newest, child) => Math.max(newest, newestIn(child)), 0);
}

// "N docs", or "x of N" while a filter hides some.
export function countLabel(total: number, shown: number): string {
  if (shown !== total) return `${String(shown)} of ${String(total)}`;
  return `${String(total)} ${total === 1 ? 'doc' : 'docs'}`;
}

export interface Row {
  node: TreeNode;
  level: number;
  parent: string | null;
}

// The rows on screen in order, the children of a closed folder left out.
export function visibleRows(
  nodes: readonly TreeNode[],
  isOpen: (folder: FolderNode) => boolean,
  level = 1,
  parent: string | null = null,
): Row[] {
  return nodes.flatMap((node) => [
    { node, level, parent },
    ...(node.kind === 'folder' && isOpen(node)
      ? visibleRows(node.children, isOpen, level + 1, node.id)
      : []),
  ]);
}

// The folders from this node down to the document, or null when it is not below it.
function trail(node: TreeNode, path: string): string[] | null {
  if (node.kind === 'file') return node.doc.path === path ? [] : null;
  for (const child of node.children) {
    const inside = trail(child, path);
    if (inside !== null) return [node.id, ...inside];
  }
  return null;
}

// The folders above a document, top down; none when the tree has no such document.
export function ancestorIds(nodes: readonly TreeNode[], path: string | null): string[] {
  if (path === null) return [];
  for (const node of nodes) {
    const found = trail(node, path);
    if (found !== null) return found;
  }
  return [];
}
