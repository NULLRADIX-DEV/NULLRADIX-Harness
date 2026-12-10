import { describe, expect, it } from 'vitest';
import {
  afterText,
  draftIndexOf,
  firstCriterion,
  inputOf,
  removeDraft,
  rowsOf,
} from './draftModel';
import type { DraftItem } from './queries';

function item(title: string, dependsOn: number[] = []): DraftItem {
  return { title, steps: [], labels: [], dependsOn };
}

describe('removeDraft', () => {
  it('drops the draft, the dependencies on it and moves later positions up', () => {
    const rows = rowsOf([item('a'), item('b', [0]), item('c', [0, 1]), item('d', [2, 1])]);
    const left = removeDraft(rows, 1);
    expect(left.map((row) => row.title)).toEqual(['a', 'c', 'd']);
    expect(left.map((row) => row.dependsOn)).toEqual([[], [0], [1]]);
  });

  it('keeps the identity of the rows that stay', () => {
    const rows = rowsOf([item('a'), item('b'), item('c')]);
    expect(removeDraft(rows, 0).map((row) => row.id)).toEqual([1, 2]);
  });

  it('removes the last draft and leaves nothing', () => {
    expect(removeDraft(rowsOf([item('a')]), 0)).toEqual([]);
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

describe('draftIndexOf', () => {
  it('reads the position of a draft field', () => {
    expect(draftIndexOf('drafts.12.title')).toBe(12);
    expect(draftIndexOf('drafts.0.steps')).toBe(0);
  });

  it('refuses other fields', () => {
    expect(draftIndexOf('drafts')).toBeNull();
    expect(draftIndexOf('text')).toBeNull();
    expect(draftIndexOf('drafts.x.title')).toBeNull();
    expect(draftIndexOf('drafts.1.steps.2')).toBeNull();
  });
});
