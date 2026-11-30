import type { BoardKnownValues, KnownValues } from '../features/knownValues/queries';
import { BOARD_ID, PROJECT_ID } from './boardServer';
import { json, type Handler } from './fakeApi';

export const BOARD_VALUES: BoardKnownValues = {
  labels: ['api', 'docs', 'web'],
  assignees: ['Ann', 'Ben'],
  targetBranches: ['main', 'release/2'],
  noteLabels: ['perf', 'ux'],
};

export const EVERYWHERE: KnownValues = {
  labels: ['api', 'docs', 'manual', 'web'],
  labelKeywords: ['auto', 'profile:large', 'model:opus', 'effort:high', 'account:max'],
  models: ['sonnet', 'opus', 'haiku'],
  efforts: ['low', 'high'],
  permissionModes: ['default', 'acceptEdits', 'plan'],
};

export const QUESTION_TAGS = ['arch', 'storage'];

// The three known-value routes of the daemon, for the board and project of the board server.
export function knownValueRoutes(): Record<string, Handler> {
  return {
    'GET /api/v1/known-values': () => json(200, EVERYWHERE),
    [`GET /api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/known-values`]: () =>
      json(200, BOARD_VALUES),
    [`GET /api/v1/projects/${PROJECT_ID}/known-values`]: () =>
      json(200, { questionTags: QUESTION_TAGS }),
  };
}

export function optionNames(list: HTMLElement): (string | null)[] {
  return Array.from(list.querySelectorAll('[role="option"]')).map((option) => option.textContent);
}
