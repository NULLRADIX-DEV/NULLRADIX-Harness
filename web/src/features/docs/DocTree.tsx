import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { Link, useNavigate } from 'react-router';
import { ChevronRightIcon } from '../../shared/ui/icons';
import { ClaudeMark } from '../board/ClaudeMark';
import { FileGlyph, FolderGlyph } from './DocIcons';
import {
  ancestorIds,
  buildTree,
  filterDocs,
  isFiltering,
  newestIn,
  visibleRows,
  type DocFilter,
  type FolderNode,
  type Row,
  type TreeNode,
} from './docTreeModel';
import { readToggled, saveToggled } from './docsStorage';
import { progressOf, progressText } from './progress/progress';
import type { SpecProgress } from './progress/queries';
import { SpecProgressPie } from './progress/SpecProgressBar';
import type { DocItem } from './queries';

function indent(level: number): number {
  return 4 + (level - 1) * 14;
}

// The tree of the documents: folders from the paths, arrow keys, Home, End, Enter and Space.
export function DocTree({
  boardId,
  docs,
  filter,
  currentPath,
  since,
  progress,
  writing,
  href,
  onNavigate,
}: {
  boardId: string;
  docs: readonly DocItem[];
  filter: DocFilter;
  currentPath: string | null;
  // documents changed after this time carry a dot; null marks none
  since: number | null;
  // the spec progress rows by spec; a document with a row shows its pie in place of its icon
  progress?: ReadonlyMap<string, SpecProgress> | undefined;
  // the document Claude writes tickets for now, if any; its row carries a pulsing mark
  writing?: string | null | undefined;
  href: (path: string) => string;
  // a document was chosen, by the pointer or the keys
  onNavigate?: () => void;
}) {
  const navigate = useNavigate();
  const filtering = isFiltering(filter);
  const full = useMemo(() => buildTree(docs), [docs]);
  const shown = useMemo(
    () => (filtering ? buildTree(filterDocs(docs, filter)) : full),
    [docs, filter, filtering, full],
  );
  // the folders that differ from the default, which is open
  const [toggled, setToggled] = useState(() => readToggled(boardId));
  const [seenPath, setSeenPath] = useState<string | null | undefined>(undefined);
  const [focusId, setFocusId] = useState<string | null>(null);
  const items = useRef(new Map<string, HTMLLIElement>());

  useEffect(() => {
    saveToggled(boardId, toggled);
  }, [boardId, toggled]);

  // a document opened from outside, such as by a link, opens the folders above it
  if (currentPath !== seenPath) {
    setSeenPath(currentPath);
    const above = ancestorIds(full, currentPath);
    if (above.some((id) => toggled.has(id))) {
      setToggled(new Set([...toggled].filter((id) => !above.includes(id))));
    }
  }

  // a filter opens every folder of a hit
  const isOpen = (folder: FolderNode) => filtering || !toggled.has(folder.id);
  const rows = visibleRows(shown, isOpen);

  function setOpen(folder: FolderNode, open: boolean) {
    const next = new Set(toggled);
    if (open) next.delete(folder.id);
    else next.add(folder.id);
    setToggled(next);
  }

  function focus(id: string | undefined) {
    if (id === undefined) return;
    setFocusId(id);
    items.current.get(id)?.focus();
  }

  function activate(node: TreeNode) {
    setFocusId(node.id);
    if (node.kind === 'folder') {
      if (!filtering) setOpen(node, !isOpen(node));
      return;
    }
    void navigate(href(node.doc.path));
    onNavigate?.();
  }

  function onKeyDown(event: KeyboardEvent<HTMLUListElement>) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const index = rows.findIndex((row) => row.node.id === focusId);
    const row = rows[index];
    if (row === undefined) return;
    const { node } = row;
    const folder = node.kind === 'folder' ? node : null;
    const moves: Readonly<Record<string, () => void>> = {
      ArrowDown: () => {
        focus(rows[index + 1]?.node.id);
      },
      ArrowUp: () => {
        focus(rows[index - 1]?.node.id);
      },
      Home: () => {
        focus(rows[0]?.node.id);
      },
      End: () => {
        focus(rows.at(-1)?.node.id);
      },
      ArrowRight: () => {
        if (folder === null) return;
        if (!isOpen(folder)) setOpen(folder, true);
        else focus(rows[index + 1]?.node.id);
      },
      ArrowLeft: () => {
        if (folder !== null && isOpen(folder) && !filtering) setOpen(folder, false);
        else focus(row.parent ?? undefined);
      },
      Enter: () => {
        activate(node);
      },
      ' ': () => {
        activate(node);
      },
    };
    const move = moves[event.key];
    if (move === undefined) return;
    event.preventDefault();
    move();
  }

  if (shown.length === 0) return <p className="docs-tree-empty muted">No documents match.</p>;

  // the first row is the tab stop until a row has the focus
  const tabStop =
    focusId !== null && rows.some((row) => row.node.id === focusId) ? focusId : rows[0]?.node.id;

  function renderRow({ node, level }: Pick<Row, 'node' | 'level'>) {
    const open = node.kind === 'folder' && isOpen(node);
    const current = node.kind === 'file' && node.doc.path === currentPath;
    // a folded folder shows the dot of what it hides
    const fresh = since !== null && (node.kind === 'file' || !open) && newestIn(node) > since;
    const counts =
      node.kind === 'file' && progress ? progressOf(node.doc.specNames, progress) : null;
    const named = fresh
      ? `${node.label}, ${node.kind === 'file' ? 'new' : 'has new documents'}`
      : node.label;
    const drafting = node.kind === 'file' && node.doc.path === writing;
    const counted = counts === null ? named : `${named}, ${progressText(counts)}`;
    const label = drafting ? `${counted}, Claude is writing tickets` : counted;
    const content = (
      <>
        {node.kind === 'folder' ? (
          <span className={open ? 'docs-chevron open' : 'docs-chevron'} aria-hidden="true">
            <ChevronRightIcon />
          </span>
        ) : (
          <span className="docs-chevron" aria-hidden="true" />
        )}
        {node.kind === 'folder' ? (
          <FolderGlyph open={open} />
        ) : counts === null ? (
          <FileGlyph group={node.doc.group} />
        ) : (
          <SpecProgressPie counts={counts} />
        )}
        <span className="docs-tree-label">{node.label}</span>
        {drafting && (
          <span className="docs-claude" aria-hidden="true">
            <ClaudeMark />
          </span>
        )}
        {fresh && <span className="docs-new-dot" aria-hidden="true" />}
      </>
    );
    return (
      <li
        key={node.id}
        ref={(element) => {
          if (element === null) items.current.delete(node.id);
          else items.current.set(node.id, element);
        }}
        role="treeitem"
        aria-label={label}
        aria-level={level}
        aria-expanded={node.kind === 'folder' ? open : undefined}
        aria-selected={node.kind === 'file' ? current : undefined}
        tabIndex={node.id === tabStop ? 0 : -1}
        className="docs-tree-item"
        onFocus={(event) => {
          if (event.target === event.currentTarget) setFocusId(node.id);
        }}
      >
        {node.kind === 'file' ? (
          <Link
            to={href(node.doc.path)}
            tabIndex={-1}
            title={node.doc.title}
            aria-current={current ? 'page' : undefined}
            className={current ? 'docs-tree-row on' : 'docs-tree-row'}
            style={{ paddingLeft: `${String(indent(level))}px` }}
            onFocus={() => {
              items.current.get(node.id)?.focus();
            }}
            onClick={() => {
              setFocusId(node.id);
              onNavigate?.();
            }}
          >
            {content}
          </Link>
        ) : (
          <div
            className="docs-tree-row"
            style={{ paddingLeft: `${String(indent(level))}px` }}
            onClick={() => {
              activate(node);
            }}
          >
            {content}
          </div>
        )}
        {node.kind === 'folder' && open && (
          <ul role="group" className="docs-tree-group">
            {node.children.map((child) => renderRow({ node: child, level: level + 1 }))}
          </ul>
        )}
      </li>
    );
  }

  return (
    <ul role="tree" aria-label="Documents" className="docs-tree" onKeyDown={onKeyDown}>
      {shown.map((node) => renderRow({ node, level: 1 }))}
    </ul>
  );
}
