import { describe, expect, it } from 'vitest';
import { sectionsOf } from '../../test/docsServer';
import { startOf, targetOf } from './editTarget';
import { rangeOfSelection, sliceLines } from './selection';

const TEXT = [
  'Before the first heading.', // 1
  '', // 2
  '# Login design', // 3
  '', // 4
  'Intro text.', // 5
  '', // 6
  '## Goals', // 7
  '', // 8
  'Sign in with **a password**', // 9
  'and a [link](https://x.test/a).', // 10
  '', // 11
  'Sign out.', // 12
  '', // 13
  '## Risks', // 14
  '', // 15
  'Sign out.', // 16
  '', // 17
].join('\n');
const SECTIONS = sectionsOf(TEXT);

describe('rangeOfSelection', () => {
  it('widens a hit in a paragraph to the block between blank lines', () => {
    expect(rangeOfSelection(TEXT, SECTIONS, 1, 'Sign in with')).toEqual({
      startLine: 9,
      endLine: 10,
    });
  });

  it('takes the whole section when the text is there twice', () => {
    const text = ['# T', '', '## A', '', 'Twice here.', '', 'Other.', '', 'Twice here.', ''].join(
      '\n',
    );
    expect(rangeOfSelection(text, sectionsOf(text), 1, 'Twice here.')).toEqual({
      startLine: 3,
      endLine: 10,
    });
  });

  it('counts a hit only in its own section, though the text is in another one too', () => {
    expect(rangeOfSelection(TEXT, SECTIONS, 1, 'Sign out.')).toEqual({
      startLine: 12,
      endLine: 12,
    });
    expect(rangeOfSelection(TEXT, SECTIONS, 2, 'Sign out.')).toEqual({
      startLine: 16,
      endLine: 16,
    });
  });

  it('takes the whole section when the text is not there', () => {
    expect(rangeOfSelection(TEXT, SECTIONS, 1, 'Nothing like this')).toEqual({
      startLine: 7,
      endLine: 13,
    });
  });

  it('takes the lines above the first heading for a selection there', () => {
    expect(rangeOfSelection(TEXT, SECTIONS, null, 'Before the first')).toEqual({
      startLine: 1,
      endLine: 1,
    });
    expect(rangeOfSelection(TEXT, SECTIONS, null, 'Intro')).toEqual({ startLine: 1, endLine: 2 });
  });

  it('takes the whole document when it has no heading', () => {
    expect(rangeOfSelection('One.\n\nTwo.\n', [], null, 'nothing')).toEqual({
      startLine: 1,
      endLine: 4,
    });
  });

  it('ignores white space and the marks that rendering removes', () => {
    const shown = 'Sign in with a   password\nand a link.';
    expect(rangeOfSelection(TEXT, SECTIONS, 1, shown)).toEqual({ startLine: 9, endLine: 10 });
  });

  it('stops the block at a heading next to the hit', () => {
    const text = '# T\n\n## A\nOne line.\n## B\nOther.\n';
    expect(rangeOfSelection(text, sectionsOf(text), 1, 'One line')).toEqual({
      startLine: 4,
      endLine: 4,
    });
  });

  it('takes the whole section for an empty selection', () => {
    expect(rangeOfSelection(TEXT, SECTIONS, 2, '  ')).toEqual({ startLine: 14, endLine: 17 });
  });
});

describe('sliceLines', () => {
  it('gives the lines of the range, a last newline as an empty line', () => {
    expect(sliceLines(TEXT, { startLine: 16, endLine: 17 })).toBe('Sign out.\n');
  });
});

describe('startOf', () => {
  const file = { content: TEXT, sections: SECTIONS, hash: 'h1' };

  it('starts a section edit on its own lines and the hash of the text', () => {
    const start = startOf(file, targetOf(SECTIONS, 1, null));
    expect(start).toMatchObject({
      range: { startLine: 7, endLine: 13 },
      hash: 'h1',
      title: 'section: Goals',
    });
  });

  it('finds the same heading in a newer text', () => {
    const newer = `# Login design\n\nNew intro.\n\n${TEXT.slice(TEXT.indexOf('## Goals'))}`;
    const start = startOf(
      { content: newer, sections: sectionsOf(newer), hash: 'h2' },
      targetOf(SECTIONS, 2, null),
    );
    expect(start?.title).toBe('section: Risks');
    expect(start?.text).toBe('## Risks\n\nSign out.\n');
    expect(start?.hash).toBe('h2');
  });

  it('keeps the turn of headings with the same text', () => {
    const text = '# T\n\n## Same\nfirst\n\n## Same\nsecond\n';
    const sections = sectionsOf(text);
    const start = startOf({ content: text, sections, hash: 'h' }, targetOf(sections, 2, null));
    expect(start?.text).toBe('## Same\nsecond\n');
  });

  it('gives nothing when the heading is gone', () => {
    const newer = '# Login design\n\n## Risks\n';
    expect(
      startOf(
        { content: newer, sections: sectionsOf(newer), hash: 'h2' },
        targetOf(SECTIONS, 1, null),
      ),
    ).toBeNull();
  });

  it('gives nothing for the text above the first heading when it is gone', () => {
    const before = `Preface.\n\n${TEXT}`;
    const target = targetOf(sectionsOf(before), null, 'Preface.');
    const newer = '# Login design\n\n## Risks\n';
    expect(startOf({ content: newer, sections: sectionsOf(newer), hash: 'h2' }, target)).toBeNull();
  });

  it('starts a passage edit with the block around the selection', () => {
    const start = startOf(file, targetOf(SECTIONS, 1, 'Sign in with'));
    expect(start?.range).toEqual({ startLine: 9, endLine: 10 });
    expect(start?.title).toBe('passage: Goals');
  });
});
