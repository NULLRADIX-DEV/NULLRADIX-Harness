import { describe, expect, it } from 'vitest';
import { autoAfterTyping, isAuto, withAuto, type AutoLabels } from './autoLabel';

const BOTH: AutoLabels = { optInLabel: 'auto', optOutLabel: 'manual' };
const IN_ONLY: AutoLabels = { optInLabel: 'auto', optOutLabel: null };
const OUT_ONLY: AutoLabels = { optInLabel: null, optOutLabel: 'manual' };
const NEITHER: AutoLabels = { optInLabel: null, optOutLabel: null };

describe('isAuto', () => {
  it.each([
    ['opted in', ['x', 'auto'], BOTH, true],
    ['not opted in', ['x'], BOTH, false],
    ['opted out wins over opted in', ['auto', 'manual'], BOTH, false],
    ['opted in without an opt-out label configured', ['auto'], IN_ONLY, true],
    ['not opted in without an opt-out label configured', [], IN_ONLY, false],
    ['no opt-in label: auto unless opted out', ['x'], OUT_ONLY, true],
    ['no opt-in label: opted out', ['manual'], OUT_ONLY, false],
    ['neither label configured: every ticket is auto', [], NEITHER, true],
    ['the match is exact and case sensitive', ['Auto'], BOTH, false],
    ['an opt-out in other case does not opt out', ['auto', 'Manual'], BOTH, true],
  ])('%s', (_name, labels, opt, expected) => {
    expect(isAuto(labels, opt)).toBe(expected);
  });
});

describe('withAuto', () => {
  it.each([
    ['on adds the opt-in label at the end', ['x'], true, BOTH, ['x', 'auto']],
    ['on drops the opt-out label', ['manual', 'x'], true, BOTH, ['x', 'auto']],
    [
      'on keeps the order of the other labels',
      ['b', 'manual', 'a'],
      true,
      BOTH,
      ['b', 'a', 'auto'],
    ],
    ['on does not duplicate the opt-in label', ['auto', 'x'], true, BOTH, ['auto', 'x']],
    ['off drops the opt-in label', ['x', 'auto', 'y'], false, BOTH, ['x', 'y']],
    ['off with the opt-in label set does not add the opt-out label', ['x'], false, BOTH, ['x']],
    ['off without an opt-in label adds the opt-out label', ['x'], false, OUT_ONLY, ['x', 'manual']],
    ['off without an opt-in label does not duplicate it', ['manual'], false, OUT_ONLY, ['manual']],
    ['on without an opt-in label drops the opt-out label', ['x', 'manual'], true, OUT_ONLY, ['x']],
    ['on without an opt-in label adds nothing', ['x'], true, OUT_ONLY, ['x']],
    ['off with only the opt-in label configured', ['auto', 'x'], false, IN_ONLY, ['x']],
    ['neither label configured: on changes nothing', ['x'], true, NEITHER, ['x']],
    ['neither label configured: off changes nothing', ['x'], false, NEITHER, ['x']],
  ])('%s', (_name, labels, on, opt, expected) => {
    expect(withAuto(labels, on, opt)).toEqual(expected);
  });

  it('does not change the list it was given', () => {
    const labels = ['x', 'manual'];
    withAuto(labels, true, BOTH);
    expect(labels).toEqual(['x', 'manual']);
  });

  it('gives a ticket the state asked for when a label is configured', () => {
    for (const opt of [BOTH, IN_ONLY, OUT_ONLY]) {
      for (const labels of [[], ['x'], ['auto'], ['manual'], ['auto', 'manual']]) {
        expect(isAuto(withAuto(labels, true, opt), opt)).toBe(true);
        expect(isAuto(withAuto(labels, false, opt), opt)).toBe(false);
      }
    }
  });
});

describe('autoAfterTyping', () => {
  it.each([
    ['the opt-in label is added', false, [], ['auto'], BOTH, true],
    ['the opt-in label is removed', true, ['auto'], [], BOTH, false],
    ['the opt-out label is added', true, [], ['manual'], BOTH, false],
    ['the opt-out label is removed, an opt-in label set', false, ['manual'], [], BOTH, false],
    [
      'the opt-out label is removed, the opt-in label typed',
      false,
      ['auto', 'manual'],
      ['auto'],
      BOTH,
      true,
    ],
    ['the opt-out label is removed, no opt-in label', false, ['manual'], [], OUT_ONLY, true],
    ['both are added at once: the opt-out wins', true, [], ['auto', 'manual'], BOTH, false],
    ['other labels change nothing', true, ['x'], ['x', 'y'], BOTH, true],
    ['a label that was there stays', false, ['auto'], ['auto', 'y'], BOTH, false],
    ['no label configured: nothing', true, [], ['auto'], NEITHER, true],
  ])('%s', (_name, auto, before, after, opt, expected) => {
    expect(autoAfterTyping(auto, before, after, opt)).toBe(expected);
  });
});
