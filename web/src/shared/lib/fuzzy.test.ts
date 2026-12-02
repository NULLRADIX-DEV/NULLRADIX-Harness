import { describe, expect, it } from 'vitest';
import { keyNumberMatch, matchWord, matchWords, mergeRanges } from './fuzzy';

function marked(word: string, text: string): string | null {
  const match = matchWord(word, text);
  if (!match) return null;
  let out = '';
  let at = 0;
  for (const [start, end] of match.ranges) {
    out += text.slice(at, start) + '[' + text.slice(start, end) + ']';
    at = end;
  }
  return out + text.slice(at);
}

describe('matchWord', () => {
  it.each([
    ['dispatcher', 'Dispatcher pause overview', '[Dispatcher] pause overview'],
    ['pause', 'Dispatcher pause overview', 'Dispatcher [pause] overview'],
    ['dpo', 'Dispatcher pause overview', '[D]ispatcher [p]ause [o]verview'],
    ['op', 'Open project', '[Op]en project'],
    ['np', 'New project', '[N]ew [p]roject'],
    ['cfg', 'Config for gates', '[C]onfig [f]or [g]ates'],
    ['lgn', 'Style the login', null],
    ['ab', 'banana', null],
    ['xyz', 'Open project', null],
    ['', 'Open project', null],
  ])('%s in %s', (word, text, expected) => {
    expect(marked(word, text)).toBe(expected);
  });

  it.each([
    ['dispatcehr', 'Dispatcher', true],
    ['dispatchre', 'Dispatcher', true],
    ['dispatchxr', 'Dispatcher', true],
    ['dispatcher', 'Dispatcher', true],
    ['dispatchr', 'Dispatcher', true],
    ['dispatchers', 'Dispatcher', false],
    ['pasue', 'Dispatcher pause overview', true],
    ['aus', 'Dispatcher pause overview', true],
    ['abc', 'abd', false],
    ['abxd', 'abcd', true],
  ])('one typo: %s vs %s is %s', (word, text, found) => {
    expect(matchWord(word, text) !== null).toBe(found);
  });

  it('tolerates a typo only from four letters', () => {
    expect(matchWord('pxu', 'pause')).toBeNull();
    expect(matchWord('paxse', 'pause')).not.toBeNull();
  });

  it('ranks word starts, initials, runs and short labels', () => {
    const score = (word: string, text: string) => matchWord(word, text)?.score ?? -Infinity;
    expect(score('pause', 'Pause now')).toBeGreaterThan(score('pause', 'Unpause now'));
    expect(score('op', 'Open project')).toBeGreaterThan(score('op', 'Stop it'));
    expect(score('pause', 'Pause')).toBeGreaterThan(
      score('pause', 'Pause the dispatcher for a while'),
    );
    expect(score('dpo', 'Dispatcher pause overview')).toBeGreaterThan(
      score('dpo', 'Dispatcher spoils'),
    );
    expect(score('inbox', 'Inbox')).toBeGreaterThan(score('inbox', 'Inbox'.padEnd(40, 'x')));
  });

  it('keeps the ranges inside the original text for any case', () => {
    expect(marked('login', 'STYLE THE LOGIN')).toBe('STYLE THE [LOGIN]');
    expect(marked('stra', 'STRASSE')).toBe('[STRA]SSE');
  });
});

describe('matchWords', () => {
  it('needs every word and merges the ranges', () => {
    const match = matchWords(['open', 'proj'], 'Open project');
    expect(match?.ranges).toEqual([
      [0, 4],
      [5, 9],
    ]);
    expect(matchWords(['open', 'nothing'], 'Open project')).toBeNull();
  });
});

describe('keyNumberMatch', () => {
  it.each([
    ['42', 'ARC-0042', [[6, 8]]],
    ['0042', 'ARC-0042', [[6, 8]]],
    ['7', 'ARC-0007', [[7, 8]]],
    ['100', 'ARC-0100', [[5, 8]]],
    ['4', 'ARC-0042', null],
    ['0', 'ARC-0042', null],
    ['arc', 'ARC-0042', null],
  ])('%s finds %s', (word, key, ranges) => {
    expect(keyNumberMatch(word, key)?.ranges ?? null).toEqual(ranges);
  });
});

describe('mergeRanges', () => {
  it('joins touching and overlapping ranges', () => {
    expect(
      mergeRanges([
        [4, 6],
        [0, 2],
        [2, 3],
        [5, 8],
      ]),
    ).toEqual([
      [0, 3],
      [4, 8],
    ]);
  });
});
