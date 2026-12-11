import type { DocRevision } from '../features/docs/revise/queries';
import { BOARD_ID } from './boardServer';
import { LIST, type docsServer } from './docsServer';
import { json, problem } from './fakeApi';

export const RUN_ID = '0190a0b0-0000-7000-8000-0000000000d1';
export const REVISIONS = `${LIST}/revisions`;
export const RUN = `/api/v1/doc-revisions/${RUN_ID}`;

export interface Start {
  path: string;
  startLine: number;
  endLine: number;
  instruction: string;
  expectedHash: string;
}

// A read answers state, proposal and failure only; path, lines, hash and original stay null.
function read(run: DocRevision): DocRevision {
  return { ...run, path: null, startLine: null, endLine: null, hash: null, original: null };
}

// The revision routes of the first board on a fake daemon; the test moves the run on by hand.
export function reviseServer(api: ReturnType<typeof docsServer>) {
  const state = {
    run: undefined as DocRevision | undefined,
    starts: [] as Start[],
    cancels: 0,
    reads: 0,
    // what the start answers instead of what the request named, such as another hash
    answer: {} as Partial<DocRevision>,
    // the next answers of a route, such as "start"
    refusals: new Map<string, Response>(),
  };

  function refused(route: string): Response | undefined {
    const response = state.refusals.get(route);
    state.refusals.delete(route);
    return response;
  }

  api.set(`POST ${REVISIONS}`, async (request) => {
    const body = (await request.json()) as Start;
    state.starts.push(body);
    const response = refused('start');
    if (response) return response;
    const lines = api.state.files.get(body.path)?.content.split('\n') ?? [];
    state.run = {
      runId: RUN_ID,
      boardId: BOARD_ID,
      state: 'running',
      path: body.path,
      startLine: body.startLine,
      endLine: body.endLine,
      hash: body.expectedHash,
      original: lines.slice(body.startLine - 1, body.endLine).join('\n'),
      proposal: null,
      failure: null,
      ...state.answer,
    };
    return json(202, state.run);
  });
  api.set(`GET ${RUN}`, () => {
    state.reads += 1;
    return state.run
      ? json(200, read(state.run))
      : problem(404, 'doc-revision-not-found', 'no run');
  });
  api.set(`DELETE ${RUN}`, () => {
    state.cancels += 1;
    const response = refused('cancel');
    if (response) return response;
    state.run = state.run && { ...state.run, state: 'cancelled' };
    return new Response(null, { status: 204 });
  });

  return {
    state,
    ready(proposal: string) {
      state.run = state.run && { ...state.run, state: 'ready', proposal };
    },
    fail(message: string) {
      state.run = state.run && {
        ...state.run,
        state: 'failed',
        failure: { code: 'doc-revision-run-failed', message },
      };
    },
  };
}
