import { describe, expect, it } from 'vitest';
import { doc, docTicket, progressRow } from '../../../test/docsServer';
import {
  CHIPS_MAX,
  bySpec,
  chipsOf,
  detailText,
  documentOf,
  groupTickets,
  progressOf,
  progressText,
  ringOf,
  sectionOf,
  ticketGroup,
  ticketsByHeading,
} from './progress';

const PATH = 'docs/superpowers/specs/2026-12-01-login-design.md';
const NAMES = [PATH, '2026-12-01-login-design', 'login'];

describe('progressOf', () => {
  it('finds the row by the path of the document', () => {
    const rows = bySpec([
      progressRow(PATH, { total: 3, done: 1 }),
      progressRow('other', { total: 9 }),
    ]);
    expect(progressOf(NAMES, rows)).toMatchObject({ total: 3, done: 1 });
  });

  it('finds the row by the file name without .md', () => {
    const rows = bySpec([progressRow('2026-12-01-login-design', { total: 2, done: 2 })]);
    expect(progressOf(NAMES, rows)).toMatchObject({ total: 2, done: 2 });
  });

  it('finds the row by the topic', () => {
    const rows = bySpec([progressRow('login', { total: 4, open: 4 })]);
    expect(progressOf(NAMES, rows)).toMatchObject({ total: 4, open: 4 });
  });

  it('adds up the rows of every spelling', () => {
    const rows = bySpec([
      progressRow(PATH, { total: 3, done: 1, blocked: 1, open: 1, notNeeded: 1 }),
      progressRow('login', { total: 4, done: 2, waiting: 1, inProgress: 1, notNeeded: 2 }),
      progressRow('2026-12-01-login-design', { total: 1, done: 1 }),
    ]);
    expect(progressOf(NAMES, rows)).toEqual({
      total: 8,
      done: 4,
      blocked: 1,
      waiting: 1,
      inProgress: 1,
      open: 1,
      notNeeded: 3,
    });
  });

  it('counts a spelling named twice once', () => {
    const rows = bySpec([progressRow('login', { total: 4, done: 2 })]);
    expect(progressOf(['login', 'login'], rows)).toMatchObject({ total: 4, done: 2 });
  });

  it('gives nothing when no row belongs to the document', () => {
    const rows = bySpec([progressRow('billing', { total: 4 })]);
    expect(progressOf(NAMES, rows)).toBeNull();
    expect(progressOf([], rows)).toBeNull();
  });
});

describe('the texts of a progress', () => {
  const counts = {
    total: 5,
    done: 2,
    blocked: 1,
    waiting: 0,
    inProgress: 1,
    open: 1,
    notNeeded: 0,
  };

  it('says how far the pie is', () => {
    expect(progressText(counts)).toBe('2 of 5 done, 1 blocked, 0 waiting');
  });

  it('says there are no tickets', () => {
    expect(progressText({ ...counts, total: 0, done: 0 })).toBe('No tickets');
  });

  it('names the tickets that are not needed', () => {
    expect(progressText({ ...counts, notNeeded: 3 })).toBe(
      '2 of 5 done, 1 blocked, 0 waiting (3 not needed)',
    );
    expect(progressText({ ...counts, total: 0, notNeeded: 2 })).toBe('No tickets (2 not needed)');
  });

  it('adds the groups the pie leaves out to the bar text', () => {
    expect(detailText(counts)).toBe('2 of 5 done, 1 blocked, 0 waiting, 1 in progress, 1 open');
    expect(detailText({ ...counts, notNeeded: 1 })).toBe(
      '2 of 5 done, 1 blocked, 0 waiting, 1 in progress, 1 open (1 not needed)',
    );
    expect(detailText({ ...counts, total: 0 })).toBe('No tickets');
  });
});

describe('the tickets of a document', () => {
  const tickets = [
    docTicket(1, { column: 'backlog' }),
    docTicket(2, { column: 'waiting' }),
    docTicket(3, { column: 'in-progress' }),
    docTicket(4, { column: 'blocked' }),
    docTicket(5, { column: 'done' }),
    docTicket(6, { column: 'not-needed' }),
    docTicket(7, { column: 'planned' }),
    docTicket(8, { column: 'in-planning' }),
  ];

  it('puts waiting and ahead-of-the-work tickets into Open', () => {
    expect(ticketGroup(docTicket(1, { column: 'waiting' }))).toBe('open');
    expect(groupTickets(tickets).open.map((ticket) => ticket.key)).toEqual([
      'ARC-0001',
      'ARC-0002',
      'ARC-0003',
      'ARC-0007',
      'ARC-0008',
    ]);
  });

  it('puts blocked ones into Blocked and finished or not needed ones into Done', () => {
    const groups = groupTickets(tickets);
    expect(groups.blocked.map((ticket) => ticket.key)).toEqual(['ARC-0004']);
    expect(groups.done.map((ticket) => ticket.key)).toEqual(['ARC-0005', 'ARC-0006']);
  });

  it('counts the ring over the tickets that are needed', () => {
    expect(ringOf(tickets)).toEqual({ done: 1, total: 7 });
    expect(ringOf([docTicket(1, { column: 'not-needed' })])).toEqual({ done: 0, total: 0 });
  });
});

describe('headings', () => {
  const sections = [
    { heading: 'Login design', level: 1, startLine: 1, endLine: 12 },
    { heading: '**Goals** and `scope`', level: 2, startLine: 5, endLine: 8 },
    { heading: 'Goals and scope', level: 2, startLine: 9, endLine: 12 },
  ];

  it('finds the first section that reads as the heading, marks aside', () => {
    expect(sectionOf(sections, 'Goals and scope')).toBe(1);
    expect(sectionOf(sections, '  Login   design ')).toBe(0);
  });

  it('finds nothing for a heading the document does not have or none at all', () => {
    expect(sectionOf(sections, 'Risks')).toBeNull();
    expect(sectionOf(sections, null)).toBeNull();
    expect(sectionOf(sections, undefined)).toBeNull();
    expect(sectionOf(sections, '  ')).toBeNull();
  });

  it('groups the tickets by the heading they name', () => {
    const found = ticketsByHeading([
      docTicket(1, { heading: 'Goals' }),
      docTicket(2, { heading: '**Goals**' }),
      docTicket(3, { heading: 'Risks' }),
      docTicket(4),
      docTicket(5, { heading: ' ' }),
    ]);
    expect([...found.keys()]).toEqual(['Goals', 'Risks']);
    expect(found.get('Goals')?.map((ticket) => ticket.key)).toEqual(['ARC-0001', 'ARC-0002']);
  });
});

describe('the chips of a heading', () => {
  const many = (count: number) => Array.from({ length: count }, (_, at) => docTicket(at + 1));

  it('shows every ticket up to five', () => {
    expect(CHIPS_MAX).toBe(5);
    expect(chipsOf(many(5))).toMatchObject({ more: 0 });
    expect(chipsOf(many(5)).shown).toHaveLength(5);
  });

  it('cuts at five and counts the rest', () => {
    const chips = chipsOf(many(8));
    expect(chips.shown.map((ticket) => ticket.key)).toEqual([
      'ARC-0001',
      'ARC-0002',
      'ARC-0003',
      'ARC-0004',
      'ARC-0005',
    ]);
    expect(chips.more).toBe(3);
  });
});

describe('documentOf', () => {
  it('takes the first document that names the spec', () => {
    const docs = [
      doc('a.md', { specNames: ['a'] }),
      doc('b.md', { specNames: ['x', 'login'] }),
      doc('c.md', { specNames: ['login'] }),
    ];
    expect(documentOf('login', docs)?.path).toBe('b.md');
    expect(documentOf('billing', docs)).toBeUndefined();
  });
});
