import { describe, expect, it } from 'vitest';
import { doc } from '../../test/docsServer';
import {
  ancestorIds,
  buildTree,
  countLabel,
  filterDocs,
  groupsOf,
  visibleRows,
  type TreeNode,
} from './docTreeModel';

const SPEC = 'docs/superpowers/specs';
const PLAN = 'docs/superpowers/plans';

// Labels of the tree as indented lines, folders with a slash.
function outline(nodes: readonly TreeNode[], depth = 0): string[] {
  return nodes.flatMap((node) => [
    `${'  '.repeat(depth)}${node.label}${node.kind === 'folder' ? '/' : ''}`,
    ...(node.kind === 'folder' ? outline(node.children, depth + 1) : []),
  ]);
}

describe('buildTree', () => {
  it('shows a folder holding only one folder as one node', () => {
    const tree = buildTree([doc(`${SPEC}/a.md`), doc(`${PLAN}/b.md`)]);
    expect(outline(tree)).toEqual([
      'docs/superpowers/',
      '  plans/',
      '    b.md',
      '  specs/',
      '    a.md',
    ]);
  });

  it('keeps a wrapper folder that holds more than one folder', () => {
    const tree = buildTree([doc(`${SPEC}/a.md`), doc('docs/adr/0001.md')]);
    expect(outline(tree)).toEqual([
      'docs/',
      '  adr/',
      '    0001.md',
      '  superpowers/specs/',
      '    a.md',
    ]);
  });

  it('does not fold a folder that also holds a file', () => {
    const tree = buildTree([doc('docs/adr/0001.md'), doc('docs/README.md')]);
    expect(outline(tree)).toEqual(['docs/', '  adr/', '    0001.md', '  README.md']);
  });

  it('puts folders before files and sorts numbers in order', () => {
    const tree = buildTree([
      doc('GLOSSARY.md'),
      doc('docs/adr/10.md'),
      doc('docs/adr/2.md'),
      doc('docs/adr/1.md'),
      doc('docs/clarification/map.md'),
    ]);
    expect(outline(tree)).toEqual([
      'docs/',
      '  adr/',
      '    1.md',
      '    2.md',
      '    10.md',
      '  clarification/',
      '    map.md',
      'GLOSSARY.md',
    ]);
  });

  it('gives a folder the id of its path, so a sibling does not change it', () => {
    const alone = buildTree([doc(`${SPEC}/a.md`)]);
    const withSibling = buildTree([doc(`${SPEC}/a.md`), doc('docs/adr/1.md')]);
    const specs = (nodes: readonly TreeNode[]): string[] => {
      const found: string[] = [];
      const walk = (node: TreeNode) => {
        if (node.kind === 'folder') {
          found.push(node.id);
          node.children.forEach(walk);
        }
      };
      nodes.forEach(walk);
      return found;
    };
    expect(specs(alone)).toEqual(['dir:docs/superpowers/specs']);
    expect(specs(withSibling)).toContain('dir:docs/superpowers/specs');
  });
});

describe('filterDocs', () => {
  const docs = [
    doc(`${SPEC}/login-design.md`, { title: 'Sign in' }),
    doc(`${PLAN}/login.md`),
    doc('docs/adr/0001-store.md', { title: 'Use SQLite' }),
  ];

  it('matches the file name or the title without regard to case', () => {
    expect(filterDocs(docs, { text: 'LOGIN', group: null }).map((d) => d.path)).toEqual([
      `${SPEC}/login-design.md`,
      `${PLAN}/login.md`,
    ]);
    expect(filterDocs(docs, { text: 'sqlite', group: null }).map((d) => d.path)).toEqual([
      'docs/adr/0001-store.md',
    ]);
  });

  it('does not match the folders of the path', () => {
    expect(filterDocs(docs, { text: 'superpowers', group: null })).toEqual([]);
  });

  it('narrows to a group, alone or with a text', () => {
    expect(filterDocs(docs, { text: '', group: 'plan' }).map((d) => d.path)).toEqual([
      `${PLAN}/login.md`,
    ]);
    expect(filterDocs(docs, { text: 'login', group: 'adr' })).toEqual([]);
  });

  it('shows folders of hits only', () => {
    const tree = buildTree(filterDocs(docs, { text: 'sqlite', group: null }));
    expect(outline(tree)).toEqual(['docs/adr/', '  0001-store.md']);
  });
});

describe('groupsOf', () => {
  it('lists the groups present in a fixed order', () => {
    expect(
      groupsOf([
        doc('docs/adr/1.md'),
        doc(`${PLAN}/a.md`),
        doc(`${SPEC}/a.md`),
        doc(`${SPEC}/b.md`),
      ]),
    ).toEqual(['spec', 'plan', 'adr']);
  });
});

describe('countLabel', () => {
  it('says how many documents there are or how many of them show', () => {
    expect(countLabel(24, 24)).toBe('24 docs');
    expect(countLabel(1, 1)).toBe('1 doc');
    expect(countLabel(24, 3)).toBe('3 of 24');
  });
});

describe('ancestorIds', () => {
  const tree = buildTree([doc(`${SPEC}/a.md`), doc('docs/adr/1.md'), doc('GLOSSARY.md')]);

  it('lists the folders above a document from the top', () => {
    expect(ancestorIds(tree, `${SPEC}/a.md`)).toEqual(['dir:docs', 'dir:docs/superpowers/specs']);
    expect(ancestorIds(tree, 'GLOSSARY.md')).toEqual([]);
  });

  it('lists none for a document the tree does not have', () => {
    expect(ancestorIds(tree, 'docs/adr/missing.md')).toEqual([]);
    expect(ancestorIds(tree, null)).toEqual([]);
  });
});

describe('visibleRows', () => {
  it('leaves out the children of a closed folder', () => {
    const tree = buildTree([doc('docs/adr/1.md'), doc('docs/clarification/m.md')]);
    const closed = (folder: { id: string }) => folder.id !== 'dir:docs/adr';
    const rows = visibleRows(tree, closed);
    expect(rows.map((row) => `${String(row.level)}:${row.node.label}`)).toEqual([
      '1:docs',
      '2:adr',
      '2:clarification',
      '3:m.md',
    ]);
    expect(rows.find((row) => row.node.label === 'adr')?.parent).toBe('dir:docs');
  });
});
