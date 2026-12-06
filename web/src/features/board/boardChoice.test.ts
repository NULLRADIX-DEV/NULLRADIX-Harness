import { describe, expect, it } from 'vitest';
import { board } from '../../test/boardServer';
import {
  choiceProjects,
  matchBoards,
  pickBoard,
  readBoardChoice,
  saveBoardChoice,
} from './boardChoice';

const blocked: Pick<Storage, 'getItem' | 'setItem'> = {
  getItem: () => {
    throw new Error('blocked');
  },
  setItem: () => {
    throw new Error('blocked');
  },
};

describe('boardChoice', () => {
  it('picks the chosen board while it exists, else the first', () => {
    const first = board({ id: 'a' });
    const second = board({ id: 'b' });
    expect(pickBoard([first, second], 'b')).toBe(second);
    expect(pickBoard([first, second], 'gone')).toBe(first);
    expect(pickBoard([], 'b')).toBeUndefined();
  });

  it('lists the known projects first and names the others by their key', () => {
    const boards = [
      board({ id: 'a', projectKey: 'ARC' }),
      board({ id: 'b', projectKey: 'NX' }),
      board({ id: 'c', projectKey: 'NX' }),
      board({ id: 'd', projectKey: 'OPS' }),
    ];
    const known = [
      { key: 'OPS', name: 'Operations' },
      { key: 'EMPTY', name: 'No boards yet' },
      { key: 'ARC', name: 'Arches' },
    ];
    expect(choiceProjects(known, boards)).toEqual([
      { key: 'OPS', name: 'Operations' },
      { key: 'EMPTY', name: 'No boards yet' },
      { key: 'ARC', name: 'Arches' },
      { key: 'NX', name: 'NX' },
    ]);
    expect(choiceProjects([], boards).map((project) => project.key)).toEqual(['ARC', 'NX', 'OPS']);
  });
});

describe('matchBoards', () => {
  const projects = [
    { key: 'ARC', name: 'Arches' },
    { key: 'NX', name: 'Nexus' },
    { key: 'EMPTY', name: 'Fresh' },
  ];
  const boards = [
    board({ id: 'a', projectKey: 'ARC', name: 'Main', ownerName: 'Ben' }),
    board({ id: 'b', projectKey: 'ARC', name: 'Roadmap', ownerName: 'Cleo' }),
    board({ id: 'c', projectKey: 'NX', name: 'Core', ownerName: 'Ben' }),
  ];
  const shown = (query: string) =>
    matchBoards(projects, boards, query).map((match) => [
      match.project.key,
      match.boards.map((entry) => entry.id),
      match.total,
    ]);

  it('keeps every project and board for an empty query', () => {
    const everything = [
      ['ARC', ['a', 'b'], 2],
      ['NX', ['c'], 1],
      ['EMPTY', [], 0],
    ];
    expect(shown('')).toEqual(everything);
    expect(shown('  ')).toEqual(everything);
  });

  it('keeps all boards of a project whose key or name matches, ignoring case', () => {
    expect(shown('arc')).toEqual([['ARC', ['a', 'b'], 2]]);
    expect(shown('NEXU')).toEqual([['NX', ['c'], 1]]);
    expect(shown('fresh')).toEqual([['EMPTY', [], 0]]);
  });

  it('keeps only the boards whose name or owner matches under other projects', () => {
    expect(shown('road')).toEqual([['ARC', ['b'], 2]]);
    expect(shown('ben')).toEqual([
      ['ARC', ['a'], 2],
      ['NX', ['c'], 1],
    ]);
    expect(shown('cleo')).toEqual([['ARC', ['b'], 2]]);
  });

  it('matches inside the text and trims the query', () => {
    expect(shown(' oadm ')).toEqual([['ARC', ['b'], 2]]);
  });

  it('finds nothing for a query no key, name or owner holds', () => {
    expect(shown('zzz')).toEqual([]);
    expect(matchBoards([], [], 'a')).toEqual([]);
  });
});

describe('boardChoice storage', () => {
  it('survives blocked storage', () => {
    expect(readBoardChoice(blocked)).toBeNull();
    expect(() => {
      saveBoardChoice(blocked, 'a');
    }).not.toThrow();
  });
});
