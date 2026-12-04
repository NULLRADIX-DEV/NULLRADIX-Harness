import { describe, expect, it } from 'vitest';
import { fileDiffs, replacement } from './diff';

describe('replacement', () => {
  it('shows removed lines, then added lines, with two lines of context around them', () => {
    const before = ['a', 'b', 'c', 'old', 'd', 'e', 'f'].join('\n');
    const after = ['a', 'b', 'c', 'new', 'd', 'e', 'f'].join('\n');
    expect(replacement(before, after)).toEqual([
      { kind: 'ctx', text: 'b' },
      { kind: 'ctx', text: 'c' },
      { kind: 'del', text: 'old' },
      { kind: 'add', text: 'new' },
      { kind: 'ctx', text: 'd' },
      { kind: 'ctx', text: 'e' },
    ]);
  });

  it('keeps only the lines that changed when a block grows', () => {
    expect(replacement('x\ny', 'x\nmid\ny')).toEqual([
      { kind: 'ctx', text: 'x' },
      { kind: 'add', text: 'mid' },
      { kind: 'ctx', text: 'y' },
    ]);
  });

  it('is all removed when nothing is put in place and all added when nothing was there', () => {
    expect(replacement('gone\nlines', '')).toEqual([
      { kind: 'del', text: 'gone' },
      { kind: 'del', text: 'lines' },
    ]);
    expect(replacement('', 'fresh')).toEqual([{ kind: 'add', text: 'fresh' }]);
  });

  it('ignores the newline at the end of a text', () => {
    expect(replacement('a\n', 'b\n')).toEqual([
      { kind: 'del', text: 'a' },
      { kind: 'add', text: 'b' },
    ]);
  });

  it('shows nothing for two equal texts', () => {
    expect(replacement('same\ntext', 'same\ntext')).toEqual([]);
  });
});

describe('fileDiffs', () => {
  it('reads the diff of an Edit from its input and counts the lines', () => {
    const [diff, ...rest] = fileDiffs('Edit', {
      file_path: 'src/a.ts',
      old_string: 'let a = 1;',
      new_string: 'let a = 2;\nlet b = 3;',
    });
    expect(rest).toEqual([]);
    expect(diff).toMatchObject({ path: 'src/a.ts', added: 2, removed: 1, whole: false });
  });

  it('joins the edits of a MultiEdit into one diff of the file', () => {
    const [diff, ...rest] = fileDiffs('MultiEdit', {
      file_path: 'src/b.ts',
      edits: [
        { old_string: 'one', new_string: 'uno' },
        { old_string: 'two', new_string: 'dos' },
        { old_string: 7, new_string: 'skipped, no text' },
      ],
    });
    expect(rest).toEqual([]);
    expect(diff?.lines.map((line) => `${line.kind}:${line.text}`)).toEqual([
      'del:one',
      'add:uno',
      'del:two',
      'add:dos',
    ]);
    expect(diff).toMatchObject({ added: 2, removed: 2 });
  });

  it('shows a Write as a file that is all new', () => {
    const [diff] = fileDiffs('Write', { file_path: 'notes.md', content: 'a\nb\nc\n' });
    expect(diff).toMatchObject({ path: 'notes.md', added: 3, removed: 0, whole: true });
  });

  it('shows the new source of a NotebookEdit', () => {
    const [diff] = fileDiffs('NotebookEdit', { notebook_path: 'n.ipynb', new_source: 'x = 1' });
    expect(diff).toMatchObject({ path: 'n.ipynb', added: 1, whole: true });
  });

  it('has no diff for other tools, malformed input or an edit without both texts', () => {
    expect(fileDiffs('Bash', { command: 'ls' })).toEqual([]);
    expect(fileDiffs('Edit', null)).toEqual([]);
    expect(fileDiffs('Edit', 'text')).toEqual([]);
    expect(fileDiffs('Edit', { file_path: 'a', old_string: 'x' })).toEqual([]);
    expect(fileDiffs('MultiEdit', { file_path: 'a', edits: 'none' })).toEqual([]);
    expect(fileDiffs('Write', { file_path: 'a' })).toEqual([]);
  });
});
