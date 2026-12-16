import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { knownValueKeys } from './queries';

describe('known values', () => {
  it('reload when a ticket, note or question changes what fields hold', () => {
    for (const entity of ['ticket', 'note', 'question']) {
      expect(liveRegistry[entity]).toContainEqual(knownValueKeys.all);
    }
    for (const entity of ['ticket', 'question']) {
      expect(liveRegistry[entity]).toContainEqual(knownValueKeys.keys);
    }
  });

  it('read the git branches again only when a board or a checkout changes', () => {
    for (const entity of ['board', 'repository']) {
      expect(liveRegistry[entity]).toContainEqual(knownValueKeys.branches);
    }
    for (const entity of ['ticket', 'note', 'question']) {
      expect(liveRegistry[entity]).not.toContainEqual(knownValueKeys.branches);
    }
  });

  it('reload the keywords when the dispatcher settings, accounts or team templates change', () => {
    for (const entity of ['dispatcher-config', 'account', 'team-template']) {
      expect(liveRegistry[entity]).toContainEqual(knownValueKeys.everywhere());
    }
  });
});
