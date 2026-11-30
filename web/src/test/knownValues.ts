import type {
  BoardKnownValues,
  KnownValues,
  ProjectKnownValues,
} from '../features/knownValues/queries';
import { BOARD_ID, PROJECT_ID } from './boardServer';
import { json, type Handler } from './fakeApi';

export const BOARD_VALUES: BoardKnownValues = {
  labels: ['api', 'docs', 'web'],
  assignees: ['Ann', 'Ben'],
  targetBranches: ['main', 'release/2'],
  specs: ['001-login', '002-pay'],
  noteLabels: ['perf', 'ux'],
};

export const BRANCHES = ['develop', 'main'];

export const EVERYWHERE: KnownValues = {
  labels: ['api', 'docs', 'manual', 'web'],
  labelKeywords: ['auto', 'profile:large', 'model:opus', 'effort:high', 'account:max'],
  models: ['sonnet', 'opus', 'haiku'],
  efforts: ['low', 'high'],
  permissionModes: ['default', 'acceptEdits', 'plan'],
  tools: ['Bash', 'Read', 'Bash(git diff:*)'],
};

export const PROJECT_VALUES: ProjectKnownValues = {
  questionTags: ['arch', 'storage'],
  tickets: [
    { key: 'ARC-0001', title: 'Show the board' },
    { key: 'ARC-0002', title: 'Serve the API' },
  ],
  questions: [
    { key: 'ARC-Q0001', title: 'Which store?' },
    { key: 'ARC-Q0002', title: 'Which host?' },
  ],
};

export const QUESTION_TAGS = PROJECT_VALUES.questionTags;

// The known-value routes of the daemon, for the board and project of the board server.
export function knownValueRoutes(): Record<string, Handler> {
  const board = `/api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}`;
  return {
    'GET /api/v1/known-values': () => json(200, EVERYWHERE),
    [`GET ${board}/known-values`]: () => json(200, BOARD_VALUES),
    [`GET ${board}/branches`]: () => json(200, { items: BRANCHES }),
    [`GET /api/v1/projects/${PROJECT_ID}/known-values`]: () => json(200, PROJECT_VALUES),
    'GET /api/v1/projects': () =>
      json(200, {
        items: [
          { id: PROJECT_ID, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
        ],
      }),
  };
}

export function optionNames(list: HTMLElement): (string | null)[] {
  return Array.from(list.querySelectorAll('[role="option"]')).map((option) => option.textContent);
}
