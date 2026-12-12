import { describe, expect, it } from 'vitest';
import { entry } from '../../test/memoryServer';
import { createInput, draftOf, fromLocalInput, patchOf, toLocalInput } from './draft';

describe('memory draft', () => {
  it('sends nothing for an untouched form', () => {
    const draft = draftOf(entry({ validFrom: 1_700_000_000_000 }));
    expect(patchOf(draft, { ...draft })).toEqual({});
  });

  it('sends the changed fields only, tags as a list', () => {
    const opened = draftOf(entry());
    const patch = patchOf(opened, { ...opened, title: ' New ', tags: 'a, b,, c', always: true });
    expect(patch).toEqual({ title: 'New', tags: ['a', 'b', 'c'], always: true });
  });

  it('sends the scope with its project or board when it changes', () => {
    const opened = draftOf(entry());
    expect(patchOf(opened, { ...opened, scope: 'project', projectId: 'p1' })).toEqual({
      scope: 'project',
      project: 'p1',
    });
    expect(patchOf(opened, { ...opened, scope: 'board', boardId: 'b1' })).toEqual({
      scope: 'board',
      board: 'b1',
    });
    const project = draftOf(entry({ scope: 'project', projectId: 'p1' }));
    expect(patchOf(project, { ...project, scope: 'global' })).toEqual({ scope: 'global' });
  });

  it('replaces both ends of the validity together and clears with null', () => {
    const opened = draftOf(entry({ validFrom: 1_700_000_000_000, validUntil: 1_800_000_000_000 }));
    const patch = patchOf(opened, { ...opened, validUntil: '' });
    expect(patch.validity).toEqual({ from: fromLocalInput(opened.validFrom), until: null });
  });

  it('turns local times into milliseconds and back', () => {
    const local = toLocalInput(1_700_000_000_000);
    expect(local).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/);
    expect(toLocalInput(fromLocalInput(local))).toBe(local);
    expect(fromLocalInput('')).toBeNull();
    expect(toLocalInput(null)).toBe('');
  });

  it('reads the details into the draft and sends only the changed ones', () => {
    const opened = draftOf(entry({ why: 'Because', howToApply: 'Often', description: 'One' }));
    expect(opened).toMatchObject({ why: 'Because', howToApply: 'Often', description: 'One' });
    expect(draftOf(entry())).toMatchObject({ why: '', howToApply: '', description: '' });
    expect(patchOf(opened, { ...opened })).toEqual({});
    expect(patchOf(opened, { ...opened, why: '', description: ' Two ' })).toEqual({
      why: '',
      description: 'Two',
    });
    expect(patchOf(opened, { ...opened, howToApply: 'Never' })).toEqual({ howToApply: 'Never' });
  });

  it('leaves blank details out of the create input', () => {
    const base = { ...draftOf(entry()), title: 'T' };
    const plain = createInput({ ...base, why: ' ', description: '' });
    expect(Object.keys(plain)).not.toContain('why');
    expect(Object.keys(plain)).not.toContain('description');
    expect(createInput({ ...base, why: 'W', howToApply: 'H', description: ' D ' })).toMatchObject({
      why: 'W',
      howToApply: 'H',
      description: 'D',
    });
  });

  it('builds the create input with the scope target', () => {
    const base = draftOf(entry());
    expect(createInput({ ...base, title: ' T ', scope: 'board', boardId: 'b1' })).toMatchObject({
      title: 'T',
      scope: 'board',
      board: 'b1',
    });
  });
});
