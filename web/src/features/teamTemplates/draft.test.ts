import { describe, expect, it } from 'vitest';
import { at, members, seat, template } from '../../test/teamServer';
import {
  budgetText,
  check,
  createOf,
  draftOf,
  fingerprint,
  limitOf,
  membersText,
  newReviewer,
  orderedSeats,
  patchOf,
  roundsText,
  seatsOf,
} from './draft';

const PROFILES = ['small', 'medium', 'large'];

describe('draftOf and seatsOf', () => {
  it('round-trips a template and renumbers the slots from zero', () => {
    const base = template('x', {
      members: [
        seat('orchestrator', 0, { profile: 'medium' }),
        seat('builder', 2),
        seat('builder', 1, { profile: 'small', prompt: 'Build' }),
        seat('reviewer', 3, { focus: 'security' }),
      ],
    });
    const draft = draftOf(base);
    expect(draft.builders.map((each) => each.profile)).toEqual(['small', '']);
    expect(seatsOf(draft)).toEqual([
      seat('orchestrator', 0, { profile: 'medium' }),
      seat('builder', 0, { profile: 'small', prompt: 'Build' }),
      seat('builder', 1),
      seat('reviewer', 0, { focus: 'security' }),
    ]);
  });

  it('starts a new template like the built-in default, with a ticket-owned profile', () => {
    const draft = draftOf(null);
    expect(draft.builders).toHaveLength(2);
    expect(draft.reviewers.map((each) => each.focus)).toEqual(['correctness', 'security']);
    expect(seatsOf(draft).every((each) => each.profile === undefined)).toBe(true);
  });

  it('trims profiles and prompts and leaves blank ones out', () => {
    const draft = draftOf(null);
    draft.orchestrator.profile = '  large ';
    draft.orchestrator.prompt = '   ';
    expect(seatsOf(draft)[0]).toEqual(seat('orchestrator', 0, { profile: 'large' }));
  });

  it('picks the first focus a new reviewer lacks', () => {
    const draft = draftOf(null);
    expect(newReviewer(draft.reviewers).focus).toBe('custom');
  });
});

describe('limitOf', () => {
  it.each([
    ['', { kind: 'none' }],
    ['  ', { kind: 'none' }],
    ['5', { kind: 'value', value: 5 }],
    [' 10 ', { kind: 'value', value: 10 }],
  ])('reads %j', (input, expected) => {
    expect(limitOf(input, 100)).toEqual(expected);
  });

  it.each(['0', '-1', '1.5', 'x', '101', '1e3'])('refuses %j', (input) => {
    expect(limitOf(input, 100).kind).toBe('bad');
  });
});

describe('check', () => {
  const ok = () => {
    const draft = draftOf(null);
    draft.name = 'fine-1';
    return draft;
  };

  it('accepts a valid draft', () => {
    expect(check(ok(), [], PROFILES).count).toBe(0);
  });

  it.each(['UPPER', 'a b', 'caf\u00e9', 'x'.repeat(41), 'single'])(
    'refuses the name %j',
    (name) => {
      const draft = ok();
      draft.name = name;
      expect(check(draft, [], PROFILES).name).toBeDefined();
    },
  );

  it('accepts 40 characters and refuses a taken name', () => {
    const draft = ok();
    draft.name = 'x'.repeat(40);
    expect(check(draft, [], PROFILES).name).toBeUndefined();
    expect(check(draft, [draft.name], PROFILES).name).toBeDefined();
  });

  it('flags a profile that does not exist, but not while the profiles are unknown', () => {
    const draft = ok();
    const builder = at(draft.builders, 0);
    draft.builders[0] = { ...builder, profile: 'gone' };
    const key = builder.key;
    expect(check(draft, [], PROFILES).seats.get(key)?.profile).toMatch(/No profile is named gone/);
    expect(check(draft, [], undefined).count).toBe(0);
  });

  it('needs a prompt for a custom reviewer only', () => {
    const draft = ok();
    const reviewer = at(draft.reviewers, 0);
    reviewer.focus = 'custom';
    expect(check(draft, [], PROFILES).seats.get(reviewer.key)?.prompt).toBe(
      'A custom reviewer needs a prompt.',
    );
    reviewer.prompt = 'Look at docs';
    expect(check(draft, [], PROFILES).count).toBe(0);
  });

  it('caps a prompt at 20000 characters', () => {
    const draft = ok();
    draft.orchestrator.prompt = 'x'.repeat(20_001);
    expect(check(draft, [], PROFILES).seats.get(draft.orchestrator.key)?.prompt).toMatch(/20000/);
  });

  it('numbers the seats in the order they are sent', () => {
    const draft = ok();
    expect(orderedSeats(draft).map((each) => each.key)).toEqual([
      draft.orchestrator.key,
      ...draft.builders.map((each) => each.key),
      ...draft.reviewers.map((each) => each.key),
    ]);
  });
});

describe('createOf and patchOf', () => {
  it('sends the project and the budgets of a new template', () => {
    const draft = draftOf(null);
    draft.name = ' fast ';
    draft.budgetCents = '250';
    expect(createOf(draft, 'p1')).toMatchObject({
      projectId: 'p1',
      name: 'fast',
      maxRounds: 3,
      budgetCents: 250,
      budgetTokens: null,
      isDefault: false,
    });
    expect('projectId' in createOf(draft, null)).toBe(false);
  });

  it('names only the changed fields', () => {
    const base = template('x', { budgetCents: 100, budgetTokens: 5 });
    const draft = draftOf(base);
    expect(patchOf(base, draft, 4)).toEqual({ version: 4 });
    draft.budgetTokens = '';
    draft.maxRounds = '2';
    draft.isDefault = true;
    draft.name = 'y';
    expect(patchOf(base, draft, 4)).toEqual({
      version: 4,
      name: 'y',
      isDefault: true,
      maxRounds: 2,
      budgetTokens: null,
    });
  });

  it('is unchanged for the same template', () => {
    const base = template('x');
    expect(fingerprint(draftOf(base))).toBe(fingerprint(draftOf(base)));
    expect(members()).toHaveLength(5);
  });
});

describe('texts', () => {
  it('counts rounds and names budgets', () => {
    expect(roundsText(template('x', { maxRounds: 1 }))).toBe('1 round');
    expect(roundsText(template('x', { maxRounds: 4 }))).toBe('4 rounds');
    expect(budgetText(template('x'))).toBe('No budget');
    expect(budgetText(template('x', { budgetCents: 5 }))).toBe('Budget $0.05');
    expect(budgetText(template('x', { budgetCents: 1999, budgetTokens: 950 }))).toBe(
      'Budget $19.99, 950 tokens',
    );
  });

  it('sums up the seats', () => {
    expect(membersText(template('x'))).toBe('2 builders, reviewers correctness and security');
    expect(
      membersText(template('x', { members: [seat('orchestrator', 0), seat('builder', 0)] })),
    ).toBe('1 builder, no reviewers');
  });
});
