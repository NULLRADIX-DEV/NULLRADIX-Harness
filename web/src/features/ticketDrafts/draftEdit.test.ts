import { describe, expect, it } from 'vitest';
import {
  addDraft,
  addLabels,
  changeRow,
  editStep,
  insertStep,
  moveStep,
  removeDraft,
  removeLabel,
  removeStep,
  setAfter,
  wouldCycle,
} from './draftEdit';
import { DRAFTS_MAX, DRAFT_STEPS_MAX, rowsOf, type DraftRow, type DraftStep } from './draftModel';
import type { DraftItem } from './queries';

function item(title: string, dependsOn: number[] = []): DraftItem {
  return { title, steps: [], labels: [], dependsOn };
}

function steps(...texts: string[]): DraftStep[] {
  return texts.map((text, id) => ({ id, text }));
}

function dependsOf(rows: readonly DraftRow[]): number[][] {
  return rows.map((row) => row.dependsOn);
}

describe('wouldCycle', () => {
  // 0 <- 1 <- 2: draft 2 waits for 1, which waits for 0
  const chain = [{ dependsOn: [] }, { dependsOn: [0] }, { dependsOn: [1] }];

  it('refuses a draft waiting for itself', () => {
    expect(wouldCycle(chain, 1, 1)).toBe(true);
  });

  it('refuses the draft that waits for it directly', () => {
    expect(wouldCycle(chain, 0, 1)).toBe(true);
  });

  it('refuses a draft that waits for it through others', () => {
    expect(wouldCycle(chain, 0, 2)).toBe(true);
  });

  it('allows the other direction and unrelated drafts', () => {
    expect(wouldCycle(chain, 2, 0)).toBe(false);
    expect(wouldCycle([...chain, { dependsOn: [] }], 3, 0)).toBe(false);
    expect(wouldCycle([...chain, { dependsOn: [] }], 0, 3)).toBe(false);
  });

  it('allows a diamond, which has two paths but no cycle', () => {
    const diamond = [{ dependsOn: [] }, { dependsOn: [0] }, { dependsOn: [0] }, { dependsOn: [1] }];
    expect(wouldCycle(diamond, 3, 2)).toBe(false);
    expect(wouldCycle(diamond, 0, 3)).toBe(true);
  });

  it('visits each draft once on a long chain', () => {
    const count = 20000;
    const long = Array.from({ length: count }, (_, at) => ({
      dependsOn: at === 0 ? [] : [at - 1],
    }));
    expect(wouldCycle(long, 0, count - 1)).toBe(true);
    expect(wouldCycle(long, count - 1, 0)).toBe(false);
  });

  it('reads the waits of each draft once on stacked diamonds, which have 2^n paths', () => {
    // layer k holds drafts 2k and 2k + 1, and both wait for both drafts of layer k - 1
    const layers = 18;
    let reads = 0;
    const stacked = Array.from({ length: layers * 2 + 1 }, (_, at) => {
      const layer = Math.floor(at / 2);
      const waits = layer === 0 ? [] : [2 * layer - 2, 2 * layer - 1];
      return {
        get dependsOn() {
          reads += 1;
          return waits;
        },
      };
    });
    // the last draft stands alone: no path reaches it, so the whole stack is searched
    const alone = stacked.length - 1;
    expect(wouldCycle(stacked, alone, 2 * layers - 1)).toBe(false);
    expect(reads).toBeLessThanOrEqual(stacked.length);
  });

  it('ends on a list that is a cycle already', () => {
    const loop = [{ dependsOn: [1] }, { dependsOn: [0] }, { dependsOn: [] }];
    expect(wouldCycle(loop, 2, 0)).toBe(false);
  });
});

describe('removeDraft', () => {
  it('drops the draft, the dependencies on it and moves later positions up', () => {
    const rows = rowsOf([item('a'), item('b', [0]), item('c', [0, 1]), item('d', [2, 1])]);
    const left = removeDraft(rows, 1);
    expect(left.map((row) => row.title)).toEqual(['a', 'c', 'd']);
    expect(dependsOf(left)).toEqual([[], [0], [1]]);
  });

  it('keeps the identity of the rows that stay', () => {
    const rows = rowsOf([item('a'), item('b'), item('c')]);
    expect(removeDraft(rows, 0).map((row) => row.id)).toEqual([1, 2]);
  });

  it('removes the last draft and leaves nothing', () => {
    expect(removeDraft(rowsOf([item('a')]), 0)).toEqual([]);
  });
});

describe('addDraft', () => {
  it('appends an empty draft with an id no other row has', () => {
    const rows = removeDraft(rowsOf([item('a'), item('b'), item('c')]), 0);
    const next = addDraft(rows);
    expect(next.map((row) => row.id)).toEqual([1, 2, 3]);
    expect(next[2]).toMatchObject({ title: '', steps: [], labels: [], dependsOn: [] });
  });

  it('adds to an empty list', () => {
    expect(addDraft([]).map((row) => row.id)).toEqual([0]);
  });

  it('adds nothing beyond the limit', () => {
    const full = rowsOf(Array.from({ length: DRAFTS_MAX }, (_, at) => item(String(at))));
    expect(addDraft(full)).toHaveLength(DRAFTS_MAX);
  });
});

describe('changeRow', () => {
  it('changes only the named draft', () => {
    const rows = rowsOf([item('a'), item('b')]);
    const next = changeRow(rows, 1, { title: 'x' });
    expect(next.map((row) => row.title)).toEqual(['a', 'x']);
    expect(next[0]).toBe(rows[0]);
  });
});

describe('setAfter', () => {
  it('adds and removes a dependency, in position order', () => {
    const rows = rowsOf([item('a'), item('b'), item('c')]);
    const both = setAfter(setAfter(rows, 2, 1, true), 2, 0, true);
    expect(dependsOf(both)).toEqual([[], [], [0, 1]]);
    expect(dependsOf(setAfter(both, 2, 0, false))).toEqual([[], [], [1]]);
  });

  it('refuses a cycle', () => {
    const rows = rowsOf([item('a'), item('b', [0]), item('c', [1])]);
    expect(dependsOf(setAfter(rows, 0, 2, true))).toEqual([[], [0], [1]]);
    expect(dependsOf(setAfter(rows, 1, 1, true))).toEqual([[], [0], [1]]);
  });

  it('leaves a dependency that is there as it is', () => {
    const rows = rowsOf([item('a'), item('b', [0])]);
    expect(dependsOf(setAfter(rows, 1, 0, true))).toEqual([[], [0]]);
    expect(dependsOf(setAfter(rows, 0, 1, false))).toEqual([[], [0]]);
  });
});

describe('steps', () => {
  it('inserts a blank step with its own id at the position', () => {
    const next = insertStep(steps('a', 'b'), 1);
    expect(next.map((step) => step.text)).toEqual(['a', '', 'b']);
    expect(new Set(next.map((step) => step.id)).size).toBe(3);
  });

  it('keeps ids apart after a removal', () => {
    const next = insertStep(removeStep(steps('a', 'b', 'c'), 0), 2);
    expect(new Set(next.map((step) => step.id)).size).toBe(3);
  });

  it('inserts nothing beyond the limit', () => {
    const full = steps(...Array.from({ length: DRAFT_STEPS_MAX }, (_, at) => String(at)));
    expect(insertStep(full, 0)).toHaveLength(DRAFT_STEPS_MAX);
    expect(insertStep(full.slice(1), 0)).toHaveLength(DRAFT_STEPS_MAX);
  });

  it('edits and removes by position', () => {
    expect(editStep(steps('a', 'b'), 1, 'x').map((step) => step.text)).toEqual(['a', 'x']);
    expect(removeStep(steps('a', 'b', 'c'), 1).map((step) => step.text)).toEqual(['a', 'c']);
  });

  it('moves a step up or down with its identity', () => {
    const list = steps('a', 'b', 'c');
    expect(moveStep(list, 1, -1).map((step) => step.text)).toEqual(['b', 'a', 'c']);
    expect(moveStep(list, 1, 1).map((step) => step.text)).toEqual(['a', 'c', 'b']);
    expect(moveStep(list, 1, 1)[2]?.id).toBe(1);
  });

  it('does not move a step past the ends', () => {
    const list = steps('a', 'b');
    expect(moveStep(list, 0, -1)).toEqual(list);
    expect(moveStep(list, 1, 1)).toEqual(list);
  });
});

describe('labels', () => {
  it('adds the labels typed, split at commas and trimmed', () => {
    expect(addLabels(['ui'], ' api , web,, ')).toEqual(['ui', 'api', 'web']);
  });

  it('keeps a label once whatever its case, with the first spelling', () => {
    expect(addLabels(['UI'], 'ui, Api, API')).toEqual(['UI', 'Api']);
  });

  it('removes one label', () => {
    expect(removeLabel(['ui', 'api'], 'ui')).toEqual(['api']);
  });
});
