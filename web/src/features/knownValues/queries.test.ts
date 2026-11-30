import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { knownValueKeys } from './queries';

describe('known values', () => {
  it('reload when a ticket, note, question or the repository of a board changes', () => {
    for (const entity of ['ticket', 'note', 'question', 'board']) {
      expect(liveRegistry[entity]).toContainEqual(knownValueKeys.all);
    }
  });

  it('reload the keywords when the dispatcher settings or the accounts change', () => {
    for (const entity of ['dispatcher-config', 'account']) {
      expect(liveRegistry[entity]).toContainEqual(knownValueKeys.everywhere());
    }
  });
});
