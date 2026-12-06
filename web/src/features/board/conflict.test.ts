import { describe, expect, it } from 'vitest';
import type { TicketChange } from '../tickets/queries';
import {
  conflictFields,
  conflictLabels,
  conflictValues,
  isLoaded,
  writes,
  type TicketConflict,
} from './conflict';

function save(change: TicketChange): TicketConflict {
  return { kind: 'save', change, version: 1 };
}

describe('ticket conflict', () => {
  it('names the fields of a save as the person knows them', () => {
    const conflict = save({ title: 'Mine', needsPlanning: true });

    expect(conflictFields(conflict)).toEqual(['title', 'needsPlanning']);
    expect(conflictLabels(conflict)).toBe('Title, Needs planning');
  });

  it('names a dependency change by one field however it goes', () => {
    const both = save({ dependsOnAdd: ['ARC-0002'], dependsOnRemove: ['ARC-0003'] });

    expect(conflictFields(both)).toEqual(['dependsOn']);
    expect(conflictLabels(both)).toBe('Depends on');
  });

  it('names the acceptance a move to done brings along', () => {
    const plain: TicketConflict = { kind: 'move', status: 'planned', version: 1 };
    const done: TicketConflict = {
      kind: 'move',
      status: 'done',
      acceptance: 'It renders',
      version: 1,
    };

    expect(conflictLabels(plain)).toBe('Status');
    expect(conflictLabels(done)).toBe('Status, Acceptance');
  });

  it('names what a save or a move would write by field', () => {
    const done: TicketConflict = {
      kind: 'move',
      status: 'done',
      acceptance: 'It renders',
      version: 1,
    };
    const plain: TicketConflict = { kind: 'move', status: 'planned', version: 1 };

    expect(conflictValues(save({ title: 'Mine' }))).toEqual({ title: 'Mine' });
    expect(conflictValues(done)).toEqual({ status: 'done', acceptance: 'It renders' });
    expect(conflictValues(plain)).toEqual({ status: 'planned' });
  });

  it('is loaded once a version newer than the sent one is here', () => {
    const sent = save({ title: 'Mine' });

    expect(isLoaded(sent, 1)).toBe(false);
    expect(isLoaded(sent, 2)).toBe(true);
  });

  it('is loaded at once for a change that was never sent', () => {
    const unsent: TicketConflict = { kind: 'save', change: { title: 'Mine' }, version: null };

    expect(isLoaded(unsent, 1)).toBe(true);
  });

  it('recognises a change that writes what a kept change wrote', () => {
    expect(writes({ labels: ['a', 'b'] }, { labels: ['a', 'b'] })).toBe(true);
    expect(writes({ assignee: null }, { assignee: null })).toBe(true);
    expect(writes({ labels: ['a'] }, { labels: ['a', 'b'] })).toBe(false);
    expect(writes({ title: 'Mine more' }, { title: 'Mine' })).toBe(false);
  });

  it('writes nothing of a kept change that shares no field with it', () => {
    expect(writes({ title: 'Mine' }, { assignee: 'Ann' })).toBe(false);
    expect(writes({ title: 'Mine' }, {})).toBe(false);
  });
});
