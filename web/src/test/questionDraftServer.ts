import type { CreateQuestionBody } from '../features/docs/questions/create';
import type { QuestionDraft, QuestionDraftItem } from '../features/docs/questions/queries';
import type { Question } from '../features/questions/queries';
import { BOARD_ID, PROJECT_ID } from './boardServer';
import { LIST, type docsServer } from './docsServer';
import { json, problem } from './fakeApi';

export const QUESTION_RUN_ID = '0190a0b0-0000-7000-8000-0000000000f2';

export const START = `${LIST}/question-drafts`;
export const RUN = `/api/v1/question-drafts/${QUESTION_RUN_ID}`;
export const CREATE = `/api/v1/projects/${PROJECT_ID}/questions`;

export function questionItem(
  title: string,
  changes: Partial<QuestionDraftItem> = {},
): QuestionDraftItem {
  return { title, description: `Why ${title}`, ...changes };
}

export function questionDraftDto(changes: Partial<QuestionDraft> = {}): QuestionDraft {
  return {
    runId: QUESTION_RUN_ID,
    boardId: BOARD_ID,
    path: 'docs/superpowers/specs/2026-12-01-login-design.md',
    state: 'running',
    drafts: [],
    dropped: [],
    failure: null,
    ...changes,
  };
}

export interface Answer {
  key: string;
  body: { version: number; text: string };
}

// The question draft routes of the first board and the question routes of its project.
export function questionDraftServer(api: ReturnType<typeof docsServer>) {
  const state = {
    run: undefined as QuestionDraft | undefined,
    startBodies: [] as unknown[],
    creates: [] as CreateQuestionBody[],
    answers: [] as Answer[],
    cancels: 0,
    // the order the requests arrived in, such as "create 1" or "answer ARC-Q0001"
    log: [] as string[],
    // the next answers of a route, such as "start" or "cancel"
    refusals: new Map<string, Response>(),
    // the answer to the create at this position (0 is the first), and to an answer by its key
    createRefusals: new Map<number, Response>(),
    answerRefusals: new Map<string, Response>(),
    // the create at this position answers when its promise is settled
    createHolds: new Map<number, Promise<void>>(),
  };

  function refused(route: string): Response | undefined {
    const response = state.refusals.get(route);
    state.refusals.delete(route);
    return response;
  }

  api.set(`POST ${START}`, async (request) => {
    state.startBodies.push(await request.json());
    const response = refused('start');
    if (response) return response;
    state.run = questionDraftDto();
    return json(202, state.run);
  });
  api.set(`GET ${RUN}`, () =>
    state.run ? json(200, state.run) : problem(404, 'question-draft-not-found', 'no such run'),
  );
  api.set(`DELETE ${RUN}`, () => {
    state.cancels += 1;
    const response = refused('cancel');
    if (response) return response;
    state.run = state.run && { ...state.run, state: 'cancelled' };
    return new Response(null, { status: 204 });
  });
  api.set(`POST ${CREATE}`, async (request) => {
    const at = state.creates.length;
    const body = (await request.json()) as CreateQuestionBody;
    state.creates.push(body);
    state.log.push(`create ${String(at + 1)}`);
    await state.createHolds.get(at);
    const response = state.createRefusals.get(at);
    if (response) return response;
    const number = at + 1;
    const key = `ARC-Q${String(number).padStart(4, '0')}`;
    const question: Question = {
      key,
      id: `0190a0b0-0000-7000-8000-${String(number).padStart(12, '0')}`,
      projectId: PROJECT_ID,
      number,
      title: body.title,
      description: body.description ?? '',
      state: 'open',
      tags: [],
      tickets: [],
      dependsOn: [],
      waitingOn: [],
      ready: true,
      originName: 'ben',
      originKind: 'human',
      researched: false,
      optionCount: 0,
      createdById: '0190a0b0-0000-7000-8000-0000000000c1',
      createdAt: 1,
      updatedAt: 1,
      version: 1,
      ...(body.occasion == null ? {} : { occasion: body.occasion }),
    };
    return json(201, { question, research: [], comments: [] });
  });
  for (let number = 1; number <= 25; number += 1) {
    const key = `ARC-Q${String(number).padStart(4, '0')}`;
    api.set(`POST /api/v1/questions/${key}/answer`, async (request) => {
      state.answers.push({ key, body: (await request.json()) as Answer['body'] });
      state.log.push(`answer ${key}`);
      const response = state.answerRefusals.get(key);
      if (response) return response;
      return json(200, {
        question: { key, state: 'answered', version: 2 },
        research: [],
        comments: [],
      });
    });
  }

  return state;
}
