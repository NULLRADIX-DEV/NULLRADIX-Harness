import { describe, expect, it } from 'vitest';
import {
  afterText,
  canCreate,
  draftFieldOf,
  emptyRow,
  firstCriterion,
  inputOf,
  isEdited,
  linesText,
  rowsOf,
  trimText,
  type DraftRow,
} from './draftModel';
import type { DraftItem } from './queries';

function item(title: string, dependsOn: number[] = []): DraftItem {
  return { title, steps: [], labels: [], dependsOn };
}

function titled(count: number): DraftRow[] {
  return rowsOf(Array.from({ length: count }, (_, at) => item(`t${String(at)}`)));
}

describe('rowsOf', () => {
  it('numbers rows and steps so a reorder keeps their identity', () => {
    const rows = rowsOf([{ ...item('a'), steps: ['one', 'two'] }, item('b')]);
    expect(rows.map((row) => row.id)).toEqual([0, 1]);
    expect(rows[0]?.steps).toEqual([
      { id: 0, text: 'one' },
      { id: 1, text: 'two' },
    ]);
  });
});

describe('inputOf', () => {
  it('sends the empty text of a missing description and acceptance', () => {
    const [row] = rowsOf([item('a', [])]);
    expect(row && inputOf(row)).toEqual({
      title: 'a',
      description: '',
      acceptance: '',
      steps: [],
      labels: [],
      dependsOn: [],
    });
  });

  it('trims the title and the steps and leaves blank steps out', () => {
    const row = {
      ...emptyRow(0),
      title: '  Build it \n',
      steps: [
        { id: 0, text: ' first ' },
        { id: 1, text: '   ' },
        { id: 2, text: 'second' },
      ],
    };
    expect(inputOf(row)).toMatchObject({ title: 'Build it', steps: ['first', 'second'] });
  });
});

describe('trimText', () => {
  it('trims what the daemon trims, where String.trim differs', () => {
    expect(trimText('\u0085 a \u0085')).toBe('a');
    const wide = String.fromCharCode(0x2003, 0x3000);
    expect(trimText(`${wide}a${String.fromCharCode(0xa0)}`)).toBe('a');
    const bom = String.fromCharCode(0xfeff);
    expect(trimText(bom)).toBe(bom);
  });

  it('keeps inner space and handles text of only space', () => {
    expect(trimText(' a  b ')).toBe('a  b');
    expect(trimText(' \t\n ')).toBe('');
    expect(trimText('')).toBe('');
  });
});

describe('isEdited', () => {
  const items = [item('a'), item('b', [0])];

  function pair(): [DraftRow, DraftRow] {
    const [first, second] = rowsOf(items);
    if (first === undefined || second === undefined) throw new Error('no rows');
    return [first, second];
  }

  it('is false for the drafts as written, and for whitespace only', () => {
    expect(isEdited(rowsOf(items), items)).toBe(false);
    const [first, second] = pair();
    const spaced = [{ ...first, title: 'a ', steps: [{ id: 0, text: ' ' }] }, second];
    expect(isEdited(spaced, items)).toBe(false);
  });

  it.each<[string, (first: DraftRow, second: DraftRow) => DraftRow[]]>([
    ['a title', (first, second) => [{ ...first, title: 'x' }, second]],
    ['a draft left out', (first) => [first]],
    ['a draft added', (first, second) => [first, second, emptyRow(2)]],
    ['a dependency', (first, second) => [first, { ...second, dependsOn: [] }]],
    ['a label', (first, second) => [{ ...first, labels: ['ui'] }, second]],
  ])('is true for %s', (_name, change) => {
    expect(isEdited(change(...pair()), items)).toBe(true);
  });
});

describe('canCreate', () => {
  it('needs 1 to 15 drafts that all have a title', () => {
    expect(canCreate([])).toBe(false);
    expect(canCreate(titled(1))).toBe(true);
    expect(canCreate(titled(15))).toBe(true);
    expect(canCreate(titled(16))).toBe(false);
    expect(canCreate([...titled(2), emptyRow(9)])).toBe(false);
    expect(canCreate(rowsOf([item('\u0085 ')]))).toBe(false);
  });
});

describe('firstCriterion', () => {
  it.each([
    ['- the form shows both fields\n- more', 'the form shows both fields'],
    ['\n  \n* [ ] checked item', 'checked item'],
    ['1. numbered', 'numbered'],
    ['plain text', 'plain text'],
    ['', ''],
    [null, ''],
  ])('reads %j as %j', (acceptance, expected) => {
    expect(firstCriterion(acceptance)).toBe(expected);
  });
});

describe('afterText', () => {
  it('shows the positions as the rows number them', () => {
    expect(afterText([0, 2])).toBe('after #1, #3');
  });
});

describe('draftFieldOf', () => {
  it('reads the position and the field of a draft field', () => {
    expect(draftFieldOf('drafts.12.title')).toEqual({ index: 12, name: 'title' });
    expect(draftFieldOf('drafts.0.dependsOn')).toEqual({ index: 0, name: 'dependsOn' });
  });

  it('refuses other fields', () => {
    expect(draftFieldOf('drafts')).toBeNull();
    expect(draftFieldOf('text')).toBeNull();
    expect(draftFieldOf('drafts.x.title')).toBeNull();
    expect(draftFieldOf('drafts.1.steps.2')).toBeNull();
  });
});

describe('the source of a draft', () => {
  const source = { heading: 'Goals', startLine: 5, endLine: 8 };

  it('is kept from the draft to the row and to what is sent', () => {
    const [row] = rowsOf([{ ...item('a'), source }]);
    expect(row?.source).toEqual(source);
    expect(row && inputOf(row)).toEqual(expect.objectContaining({ source }));
  });

  it('is left out for a draft without one', () => {
    const [row] = rowsOf([{ ...item('a'), source: null }]);
    expect(row && 'source' in row).toBe(false);
    expect(row && 'source' in inputOf(row)).toBe(false);
  });

  it('says its lines', () => {
    expect(linesText(source)).toBe('Lines 5-8');
    expect(linesText({ heading: null, startLine: 9, endLine: 9 })).toBe('Line 9');
  });
});
