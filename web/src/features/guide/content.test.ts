import { describe, expect, it } from 'vitest';
import commands from './commands.json';
import { SECTIONS, commandText, type GuideOption, type GuideStep } from './content';

const STEP_LISTS = SECTIONS.flatMap((section) =>
  section.blocks.flatMap((block) => (block.kind === 'steps' ? [block] : [])),
);
const STEPS: readonly GuideStep[] = STEP_LISTS.flatMap((list) => list.steps);
const WAYS: readonly (GuideStep | GuideOption)[] = STEPS.flatMap((step) => [
  step,
  ...(step.options ?? []),
]);

describe('the commands of the guide', () => {
  it('have an id each, and a command a person can paste', () => {
    const ids = commands.map(({ id }) => id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const { id, command } of commands) {
      expect(command.startsWith('nullradix ') || command.startsWith('/'), id).toBe(true);
    }
  });

  it('are all named by a step by their id, and every id a step names exists', () => {
    const named = new Set(WAYS.flatMap((way) => (way.command === undefined ? [] : [way.command])));
    const known = new Set(commands.map(({ id }) => id));
    expect([...named].filter((id) => !known.has(id))).toEqual([]);
    expect([...known].filter((id) => !named.has(id))).toEqual([]);
  });

  it('are found by their id, and an unknown id is refused', () => {
    expect(commandText('open')).toBe('nullradix open');
    expect(() => commandText('no-such-command')).toThrow('no-such-command');
  });
});

describe('the steps of the guide', () => {
  it('each tell a way to do them: a command, a place, or options that do', () => {
    for (const step of STEPS) {
      if (step.options === undefined) {
        expect(step.command !== undefined || step.place !== undefined, step.step).toBe(true);
        continue;
      }
      expect(step.options.length, step.step).toBeGreaterThan(1);
      for (const option of step.options) {
        expect(option.command !== undefined || option.place !== undefined, option.label).toBe(true);
      }
    }
  });

  it('have titles that differ within a list, and option labels that differ within a step', () => {
    for (const list of STEP_LISTS) {
      const titles = list.steps.map(({ step }) => step);
      expect(new Set(titles).size, list.label).toBe(titles.length);
    }
    for (const step of STEPS) {
      const labels = (step.options ?? []).map(({ label }) => label);
      expect(new Set(labels).size, step.step).toBe(labels.length);
    }
  });
});

describe('the sections of the guide', () => {
  it('come in the order of the plan, with the setup the first start guide links to', () => {
    expect(SECTIONS.map(({ id }) => id)).toEqual([
      'workflow',
      'dispatcher',
      'terminal',
      'setup',
      'update',
      'customize',
      'terms',
      'faq',
    ]);
  });

  it('are written in ASCII like the rest of the interface', () => {
    const text = JSON.stringify(SECTIONS) + JSON.stringify(commands);
    expect(/[^ -~]/u.exec(text)).toBeNull();
  });
});
