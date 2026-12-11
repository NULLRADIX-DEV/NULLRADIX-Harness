import { describe, expect, it } from 'vitest';
import { sectionsOf } from '../../../test/docsServer';
import { commentTarget } from './draft';

const CONTENT = [
  'Preface.',
  '',
  '# Login design',
  '',
  '## Goals',
  '',
  'Sign in.',
  '',
  '## Risks',
  '',
  'None.',
  '',
].join('\n');
const DATA = { content: CONTENT, sections: sectionsOf(CONTENT) };

describe('commentTarget', () => {
  it('takes the quote, the heading above it and its lines', () => {
    expect(commentTarget(DATA, { text: 'Sign in.', index: 1, mapped: true })).toEqual({
      quote: 'Sign in.',
      heading: 'Goals',
      lines: { startLine: 7, endLine: 7 },
    });
  });

  it('has no heading above the first one, and the lines before it', () => {
    expect(commentTarget(DATA, { text: 'Preface.', index: null, mapped: true })).toEqual({
      quote: 'Preface.',
      heading: null,
      lines: { startLine: 1, endLine: 1 },
    });
  });

  it('gives the quote alone when the rendered headings do not match the sections', () => {
    expect(commentTarget(DATA, { text: 'Sign in.', index: 1, mapped: false })).toEqual({
      quote: 'Sign in.',
      heading: null,
      lines: null,
    });
  });
});
