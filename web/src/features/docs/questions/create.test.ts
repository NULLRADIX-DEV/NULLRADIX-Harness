import { describe, expect, it } from 'vitest';
import { docTicket } from '../../../test/docsServer';
import {
  bodyOf,
  canCreate,
  createInOrder,
  cutText,
  descriptionOf,
  descriptionRoom,
  occasionOf,
  rowsOf,
  sourceLine,
  ticketsFor,
  type QuestionRow,
  type QuestionWrites,
} from './create';

const PATH = 'docs/superpowers/specs/2026-12-01-login-design.md';

// the limits of the daemon, spelled out so that a changed constant is noticed
const DESCRIPTION_MAX = 20000;
const OCCASION_MAX = 400;
const TICKETS_MAX = 100;

function row(changes: Partial<QuestionRow> = {}): QuestionRow {
  return {
    id: 0,
    title: 'Which store?',
    description: 'Files or a database.',
    answer: '',
    source: { heading: 'Goals', startLine: 5, endLine: 7 },
    ...changes,
  };
}

// A draft without a place in the document, as a text of the model without lines gives it.
function bare(): QuestionRow {
  return { id: 0, title: 'Which store?', description: 'Files or a database.', answer: '' };
}

describe('the source line', () => {
  it('names the path, the heading and the lines', () => {
    expect(sourceLine(PATH, { heading: 'Goals', startLine: 5, endLine: 7 })).toBe(
      `Source: ${PATH} > Goals (lines 5-7)`,
    );
  });

  it('leaves the heading part out when there is none or it is blank', () => {
    const line = `Source: ${PATH} (lines 3-3)`;
    expect(sourceLine(PATH, { heading: null, startLine: 3, endLine: 3 })).toBe(line);
    expect(sourceLine(PATH, { startLine: 3, endLine: 3 })).toBe(line);
    expect(sourceLine(PATH, { heading: '  ', startLine: 3, endLine: 3 })).toBe(line);
  });

  it('keeps a heading on one line', () => {
    expect(sourceLine(PATH, { heading: 'Two\nlines\r\nhere', startLine: 1, endLine: 2 })).toBe(
      `Source: ${PATH} > Two lines here (lines 1-2)`,
    );
  });
});

describe('the description of a question', () => {
  it('is the text, a blank line and the source line', () => {
    expect(descriptionOf(row(), PATH)).toBe(
      `Files or a database.\n\nSource: ${PATH} > Goals (lines 5-7)`,
    );
  });

  it('trims the text and is only the source line when the text is empty', () => {
    expect(descriptionOf(row({ description: '  hi \n' }), PATH)).toBe(
      `hi\n\nSource: ${PATH} > Goals (lines 5-7)`,
    );
    expect(descriptionOf(row({ description: ' \n' }), PATH)).toBe(
      `Source: ${PATH} > Goals (lines 5-7)`,
    );
  });

  it('is the text alone when the draft has no source', () => {
    expect(descriptionOf(bare(), PATH)).toBe('Files or a database.');
  });

  it('leaves room for the source line and nothing is cut just inside the room', () => {
    const line = sourceLine(PATH, { heading: 'Goals', startLine: 5, endLine: 7 });
    const room = descriptionRoom(row(), PATH);
    expect(room).toBe(DESCRIPTION_MAX - 2 - line.length);
    const inside = descriptionOf(row({ description: 'x'.repeat(room) }), PATH);
    expect(inside.length).toBe(DESCRIPTION_MAX);
    const outside = descriptionOf(row({ description: 'x'.repeat(room + 1) }), PATH);
    expect(outside.length).toBe(DESCRIPTION_MAX + 1);
  });

  it('has the whole limit without a source', () => {
    expect(descriptionRoom(bare(), PATH)).toBe(DESCRIPTION_MAX);
  });
});

describe('the occasion', () => {
  it('names the document', () => {
    expect(occasionOf(PATH)).toBe(`Document ${PATH}`);
  });

  it('is cut to the limit, and a path just inside it is kept', () => {
    const prefix = 'Document '.length;
    const inside = 'a'.repeat(OCCASION_MAX - prefix);
    expect(occasionOf(inside)).toBe(`Document ${inside}`);
    expect(occasionOf(`${inside}b`)).toBe(`Document ${inside}`);
    expect(occasionOf(`${inside}bcdef`).length).toBe(OCCASION_MAX);
  });

  it('never splits a surrogate pair', () => {
    expect(cutText('ab\u{1f600}', 3)).toBe('ab');
    expect(cutText('ab\u{1f600}', 4)).toBe('ab\u{1f600}');
    const path = `${'a'.repeat(OCCASION_MAX - 'Document '.length - 1)}\u{1f600}`;
    expect(occasionOf(path)).toBe(`Document ${'a'.repeat(OCCASION_MAX - 'Document '.length - 1)}`);
  });
});

describe('the tickets of a question', () => {
  const tickets = [
    docTicket(1, { heading: 'Goals' }),
    docTicket(2, { heading: 'Risks' }),
    docTicket(3, { heading: 'Goals' }),
    docTicket(4),
  ];

  it('are the tickets of the same heading, in order', () => {
    expect(ticketsFor(row(), tickets)).toEqual(['ARC-0001', 'ARC-0003']);
  });

  it('are none for a draft without a heading, or a blank one', () => {
    expect(
      ticketsFor(row({ source: { heading: null, startLine: 1, endLine: 1 } }), tickets),
    ).toEqual([]);
    expect(
      ticketsFor(row({ source: { heading: ' ', startLine: 1, endLine: 1 } }), tickets),
    ).toEqual([]);
    expect(ticketsFor(bare(), tickets)).toEqual([]);
  });

  it('are at most the limit', () => {
    const many = Array.from({ length: TICKETS_MAX + 1 }, (_, at) =>
      docTicket(at + 1, { heading: 'Goals' }),
    );
    expect(ticketsFor(row(), many)).toHaveLength(TICKETS_MAX);
  });

  it('go into the request with the title, the description and the occasion', () => {
    expect(bodyOf(row({ title: '  Which store? ' }), PATH, tickets)).toEqual({
      title: 'Which store?',
      description: `Files or a database.\n\nSource: ${PATH} > Goals (lines 5-7)`,
      occasion: `Document ${PATH}`,
      tickets: ['ARC-0001', 'ARC-0003'],
    });
  });
});

describe('the drafts of a run', () => {
  const items = [
    { title: 'A', description: 'a' },
    { title: 'B', description: 'b', source: { heading: 'H', startLine: 1, endLine: 2 } },
    { title: 'C', description: 'c' },
  ];

  it('are numbered by their place in the run, and made ones are left out', () => {
    expect(rowsOf(items, [1], 'docs/a.md').map((one) => [one.id, one.title])).toEqual([
      [0, 'A'],
      [2, 'C'],
    ]);
  });

  it('come with a description that leaves room for the source line', () => {
    const long = [
      {
        title: 'B',
        description: 'x'.repeat(30000),
        source: { heading: 'H', startLine: 1, endLine: 2 },
      },
      { title: 'C', description: 'y'.repeat(30000) },
    ];
    const [withSource, plain] = rowsOf(long, [], 'docs/a.md');
    expect(descriptionOf(withSource ?? row(), 'docs/a.md')).toHaveLength(DESCRIPTION_MAX);
    expect(plain?.description).toHaveLength(DESCRIPTION_MAX);
  });

  it('can be created with a title within the limit', () => {
    expect(canCreate([row()])).toBe(true);
    expect(canCreate([])).toBe(false);
    expect(canCreate([row(), row({ id: 1, title: '  ' })])).toBe(false);
    expect(canCreate([row({ title: 'x'.repeat(400) })])).toBe(true);
    expect(canCreate([row({ title: 'x'.repeat(401) })])).toBe(false);
  });
});

describe('creating in order', () => {
  const rows = [
    row({ id: 0, title: 'One', answer: 'Yes' }),
    row({ id: 1, title: 'Two' }),
    row({ id: 2, title: 'Three', answer: 'No' }),
  ];

  function writes(
    refuseCreate: number[] = [],
    refuseAnswer: string[] = [],
  ): { log: string[]; writes: QuestionWrites } {
    const log: string[] = [];
    return {
      log,
      writes: {
        create: (body) => {
          const number = log.filter((entry) => entry.startsWith('create')).length + 1;
          log.push(`create ${body.title}`);
          if (refuseCreate.includes(number - 1)) return Promise.reject(new Error('refused'));
          return Promise.resolve({ key: `ARC-Q000${String(number)}`, version: 1 });
        },
        answer: (key, version, text) => {
          log.push(`answer ${key} ${String(version)} ${text}`);
          return refuseAnswer.includes(key)
            ? Promise.reject(new Error('no answer'))
            : Promise.resolve();
        },
      },
    };
  }

  it('sends one request per draft in order and the answer right after its question', async () => {
    const run = writes();
    const results = await createInOrder(rows, PATH, [], run.writes);
    expect(run.log).toEqual([
      'create One',
      'answer ARC-Q0001 1 Yes',
      'create Two',
      'create Three',
      'answer ARC-Q0003 1 No',
    ]);
    expect(results.map((result) => result.kind)).toEqual(['created', 'created', 'created']);
  });

  it('leaves a refused draft behind and goes on with the others, with no answer for it', async () => {
    const run = writes([0]);
    const results = await createInOrder(rows, PATH, [], run.writes);
    expect(run.log).toEqual(['create One', 'create Two', 'create Three', 'answer ARC-Q0003 1 No']);
    expect(results.map((result) => result.kind)).toEqual(['failed', 'created', 'created']);
  });

  it('keeps a question whose answer was refused, and says it is not answered', async () => {
    const run = writes([], ['ARC-Q0001']);
    const [first, second] = await createInOrder(rows, PATH, [], run.writes);
    expect(first).toMatchObject({ kind: 'created', key: 'ARC-Q0001', answered: false });
    expect(first?.kind === 'created' && first.answerError).toBeInstanceOf(Error);
    expect(second).toMatchObject({ kind: 'created', answered: false, answerError: null });
  });

  it('does not answer with a blank answer', async () => {
    const run = writes();
    await createInOrder([row({ answer: ' \n ' })], PATH, [], run.writes);
    expect(run.log).toEqual(['create Which store?']);
  });
});
