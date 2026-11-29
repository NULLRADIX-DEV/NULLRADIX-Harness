import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { machineKeys } from './manage';
import { boardKeys } from './queries';

describe('the live keys of the machines', () => {
  it('refetch the runners and the repositories when the daemon reports a change', () => {
    expect(liveRegistry['runner']).toContainEqual(machineKeys.runners);
    expect(liveRegistry['repository']).toContainEqual(machineKeys.repositories);
  });

  it('refetch the boards when a repository changes, as a board shows its name', () => {
    expect(liveRegistry['repository']).toContainEqual(boardKeys.all);
  });
});
