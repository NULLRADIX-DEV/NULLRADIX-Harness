import { describe, expect, it } from 'vitest';
import { NO_FILTER, filterQuestions, isFiltering, linksOf, tagsOf } from './filter';
import type { Question } from './queries';

function question(key: string, overrides: Partial<Question> = {}): Question {
  return {
    key,
    id: `0190a0b0-0000-7000-8000-0000000${key.slice(-5)}`,
    projectId: '0190a0b0-0000-7000-8000-0000000000a1',
    number: 1,
    title: key,
    description: '',
    state: 'open',
    tags: [],
    tickets: [],
    dependsOn: [],
    waitingOn: [],
    ready: true,
    originName: 'claude',
    originKind: 'session',
    researched: false,
    optionCount: 0,
    createdById: '0190a0b0-0000-7000-8000-0000000000c1',
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    ...overrides,
  };
}

const QUESTIONS = [
  question('ARC-Q0001', {
    title: 'Which store?',
    tags: ['storage'],
    tickets: [{ key: 'ARC-0002', title: 'Logout', status: 'backlog' }],
    researched: true,
  }),
  question('ARC-Q0002', {
    description: 'Hosting costs',
    tags: ['ops', 'storage'],
    originKind: 'human',
    waitingOn: [{ key: 'ARC-Q0001', state: 'open' }],
  }),
  question('ARC-Q0003', { occasion: 'planning ARC-0001' }),
];

function keys(found: readonly Question[]): string[] {
  return found.map((entry) => entry.key);
}

describe('question filters', () => {
  it('keeps every question without a criterion', () => {
    expect(isFiltering(NO_FILTER)).toBe(false);
    expect(keys(filterQuestions(QUESTIONS, NO_FILTER))).toEqual([
      'ARC-Q0001',
      'ARC-Q0002',
      'ARC-Q0003',
    ]);
  });

  it('needs every criterion set to hold', () => {
    const storage = { ...NO_FILTER, tag: 'storage' };
    expect(keys(filterQuestions(QUESTIONS, storage))).toEqual(['ARC-Q0001', 'ARC-Q0002']);
    expect(keys(filterQuestions(QUESTIONS, { ...storage, origin: 'human' }))).toEqual([
      'ARC-Q0002',
    ]);
    expect(keys(filterQuestions(QUESTIONS, { ...NO_FILTER, link: 'ARC-0002' }))).toEqual([
      'ARC-Q0001',
    ]);
    expect(keys(filterQuestions(QUESTIONS, { ...NO_FILTER, waiting: true }))).toEqual([
      'ARC-Q0002',
    ]);
    expect(keys(filterQuestions(QUESTIONS, { ...NO_FILTER, researched: true }))).toEqual([
      'ARC-Q0001',
    ]);
  });

  it('searches key, title, description, occasion, tags and tickets without case', () => {
    const search = (text: string) => keys(filterQuestions(QUESTIONS, { ...NO_FILTER, text }));
    expect(search(' STORE ')).toEqual(['ARC-Q0001']);
    expect(search('hosting')).toEqual(['ARC-Q0002']);
    expect(search('arc-0001')).toEqual(['ARC-Q0003']);
    expect(search('arc-0002')).toEqual(['ARC-Q0001']);
    expect(search('ops')).toEqual(['ARC-Q0002']);
    expect(search('arc-q0003')).toEqual(['ARC-Q0003']);
  });

  it('tells a search from the other criteria', () => {
    expect(isFiltering({ ...NO_FILTER, text: 'x' })).toBe(true);
    expect(isFiltering({ ...NO_FILTER, text: 'x' }, false)).toBe(false);
    expect(isFiltering({ ...NO_FILTER, researched: true }, false)).toBe(true);
  });

  it('offers the tags and tickets of the questions, sorted, and keeps a chosen ticket', () => {
    expect(tagsOf(QUESTIONS)).toEqual(['ops', 'storage']);
    expect(linksOf(QUESTIONS, '')).toEqual(['ARC-0002']);
    expect(linksOf(QUESTIONS, 'ARC-0009')).toEqual(['ARC-0002', 'ARC-0009']);
  });
});
