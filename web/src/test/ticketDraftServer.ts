import type { DraftInput, DraftItem, TicketDraft } from '../features/ticketDrafts/queries';
import { BOARD_ID, PROJECT_ID, ticket } from './boardServer';
import { json, problem, type fakeApi } from './fakeApi';

export const DRAFT_RUN_ID = '0190a0b0-0000-7000-8000-0000000000f1';

const BOARD_PATH = `/api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/ticket-drafts`;
const DRAFT_PATH = `/api/v1/ticket-drafts/${DRAFT_RUN_ID}`;

export function draftItem(title: string, changes: Partial<DraftItem> = {}): DraftItem {
  return {
    title,
    description: `Why ${title}`,
    acceptance: `- ${title} works`,
    steps: [],
    labels: [],
    dependsOn: [],
    ...changes,
  };
}

export function draftDto(changes: Partial<TicketDraft> = {}): TicketDraft {
  return {
    runId: DRAFT_RUN_ID,
    projectId: PROJECT_ID,
    boardId: BOARD_ID,
    state: 'running',
    createdAt: Date.now(),
    drafts: [],
    dropped: [],
    failure: null,
    ...changes,
  };
}

// A 409 for a title an open ticket has, or another draft of the batch.
export function duplicate(index: number, existing: string | null = 'ARC-0007'): Response {
  const body = {
    type: 'about:blank',
    title: 'Conflict',
    status: 409,
    code: 'ticket-duplicate',
    detail: 'taken',
    ...(existing === null ? {} : { existing }),
    errors: [
      { field: `drafts.${String(index)}.title`, message: `draft ${String(index + 1)} is taken` },
    ],
  };
  return new Response(JSON.stringify(body), {
    status: 409,
    headers: { 'content-type': 'application/problem+json' },
  });
}

// The draft routes of one board on a fake daemon; the test moves the draft on by hand.
export function ticketDraftServer(api: ReturnType<typeof fakeApi>) {
  const state = {
    draft: undefined as TicketDraft | undefined,
    starts: [] as string[],
    // the whole body of each start and accept, as the page sent it
    startBodies: [] as unknown[],
    acceptBodies: [] as unknown[],
    accepts: [] as DraftInput[][],
    cancels: 0,
    reads: 0,
    // an answer of a route, such as "start", held back until the promise settles
    holds: new Map<string, Promise<void>>(),
    // the next answers of a route, such as "start"
    refusals: new Map<string, Response>(),
  };

  function refused(route: string): Response | undefined {
    const response = state.refusals.get(route);
    state.refusals.delete(route);
    return response;
  }

  api.set(`POST ${BOARD_PATH}`, async (request) => {
    const body = (await request.json()) as { text?: string };
    state.startBodies.push(body);
    if (body.text !== undefined) state.starts.push(body.text);
    await state.holds.get('start');
    const response = refused('start');
    if (response) return response;
    state.draft = draftDto();
    return json(202, state.draft);
  });
  api.set(`GET ${DRAFT_PATH}`, () => {
    state.reads += 1;
    return state.draft
      ? json(200, state.draft)
      : problem(404, 'ticket-draft-not-found', 'no such draft');
  });
  api.set(`DELETE ${DRAFT_PATH}`, () => {
    state.cancels += 1;
    const response = refused('cancel');
    if (response) return response;
    state.draft = state.draft && { ...state.draft, state: 'cancelled' };
    return new Response(null, { status: 204 });
  });
  api.set(`POST ${BOARD_PATH}/${DRAFT_RUN_ID}/accept`, async (request) => {
    const body = (await request.json()) as { drafts: DraftInput[] };
    state.acceptBodies.push(body);
    state.accepts.push(body.drafts);
    await state.holds.get('accept');
    const response = refused('accept');
    if (response) return response;
    const items = body.drafts.map((draft, at) =>
      ticket({ number: at + 1, title: draft.title, needsPlanning: true }),
    );
    return json(201, { items });
  });

  return state;
}
