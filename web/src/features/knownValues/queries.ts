import {
  queryOptions,
  useMutation,
  useQueries,
  useQuery,
  useQueryClient,
} from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import type { OptionGroup } from '../../shared/ui/Combobox';
import { boardsQuery } from '../boards/queries';

export type BoardKnownValues = components['schemas']['BoardKnownValues'];
export type ProjectKnownValues = components['schemas']['ProjectKnownValues'];
export type KnownValues = components['schemas']['KnownValues'];
export type CodexModel = components['schemas']['CodexModelDto'];
export type TitledKey = components['schemas']['TitledKeyDto'];
export type CreatedBranch = components['schemas']['CreatedBranchDto'];

export const knownValueKeys = {
  all: ['known-values'] as const,
  everywhere: () => [...knownValueKeys.all, 'everywhere'] as const,
  board: (boardId: string) => [...knownValueKeys.all, 'board', boardId] as const,
  project: (projectId: string) => [...knownValueKeys.all, 'project', projectId] as const,
  // apart from the rest: git runs for them, and only boards and checkouts change them
  branches: ['known-branches'] as const,
  branchesOf: (boardId: string) => [...knownValueKeys.branches, boardId] as const,
  keys: ['known-keys'] as const,
};

// Lists follow holders; keywords dispatcher, accounts, templates; git branches boards.
export const knownValuesLive: ChangeRegistry = {
  ticket: [knownValueKeys.all, knownValueKeys.keys],
  note: [knownValueKeys.all],
  question: [knownValueKeys.all, knownValueKeys.keys],
  board: [knownValueKeys.branches],
  repository: [knownValueKeys.branches],
  'dispatcher-config': [knownValueKeys.everywhere()],
  account: [knownValueKeys.everywhere()],
  'team-template': [knownValueKeys.everywhere()],
};

export const KNOWN_VALUES_PROBLEM =
  'Known values could not be loaded; any value can still be typed.';

export function knownValuesQuery() {
  return queryOptions({
    queryKey: knownValueKeys.everywhere(),
    queryFn: async () => unwrap(await api.GET('/api/v1/known-values')),
  });
}

export function boardKnownValuesQuery(projectId: string, boardId: string) {
  return queryOptions({
    queryKey: knownValueKeys.board(boardId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/known-values', {
          params: { path: { projectId, boardId } },
        }),
      ),
  });
}

export function branchesQuery(projectId: string, boardId: string) {
  return queryOptions({
    queryKey: knownValueKeys.branchesOf(boardId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/branches', {
          params: { path: { projectId, boardId } },
        }),
      ).items,
  });
}

export interface CreateBranchVars {
  projectId: string;
  boardId: string;
  name: string;
}

// Creates the branch locally in the board's repository; the branch list refetches before it ends.
export function useCreateBranch() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, name }: CreateBranchVars) =>
      unwrap(
        await api.POST('/api/v1/projects/{projectId}/boards/{boardId}/branches', {
          params: { path: { projectId, boardId } },
          body: { name },
        }),
      ),
    onSuccess: async (_created, { boardId }) => {
      await queryClient.invalidateQueries({ queryKey: knownValueKeys.branchesOf(boardId) });
    },
  });
}

export function projectKnownValuesQuery(projectId: string) {
  return queryOptions({
    queryKey: knownValueKeys.project(projectId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/known-values', {
          params: { path: { projectId } },
        }),
      ),
  });
}

export interface Choices {
  // None while a list is still loading; a failed list adds nothing.
  options: string[] | undefined;
  problem: string | undefined;
  // Titles of ticket and question keys, names of Codex models.
  hints?: ReadonlyMap<string, string>;
  // Options listed together under a heading.
  groups?: readonly OptionGroup[];
}

interface Source<T> {
  data: T | undefined;
  isError: boolean;
}

function choices(...sources: Source<readonly string[]>[]): Choices {
  const failed = sources.some((source) => source.isError);
  const loading = sources.some((source) => !source.isError && source.data === undefined);
  return {
    options: loading ? undefined : sources.flatMap((source) => source.data ?? []),
    problem: failed ? KNOWN_VALUES_PROBLEM : undefined,
  };
}

function titled(...sources: Source<readonly TitledKey[]>[]): Choices {
  const keys = sources.map((source) => ({
    isError: source.isError,
    data: source.data?.map((item) => item.key),
  }));
  const hints = new Map(
    sources.flatMap((source) => source.data ?? []).map((i) => [i.key, i.title]),
  );
  return { ...choices(...keys), hints };
}

function picked<T, K extends keyof T>(source: Source<T>, list: K): Source<T[K]> {
  return { isError: source.isError, data: source.data?.[list] };
}

// Names that tell their agent, for `model:` labels no list holds.
const CLAUDE_NAMES = /^(claude-|(default|sonnet|opus|haiku|fable|best|opusplan)(\[1m\])?$)/;
const CODEX_NAMES = /^(gpt-|codex-|o\d)/;

// The `model:` labels of each agent; a name both lists know is Claude's.
function modelGroups(
  values: KnownValues | undefined,
  options: readonly string[] | undefined,
): OptionGroup[] {
  const prefix = 'model:';
  const claude = (values?.models ?? []).map((model) => `${prefix}${model}`);
  const codex = (values?.codexModels ?? [])
    .map((model) => `${prefix}${model.slug}`)
    .filter((option) => !claude.includes(option));
  const listed = new Set([...claude, ...codex]);
  const others = (options ?? []).filter(
    (option) => option.startsWith(prefix) && !listed.has(option),
  );
  const named = (family: RegExp) =>
    others.filter((option) => family.test(option.slice(prefix.length)));
  return [
    { label: 'Claude', options: [...claude, ...named(CLAUDE_NAMES)] },
    { label: 'Codex', options: [...codex, ...named(CODEX_NAMES)] },
  ];
}

type BoardList = 'labels' | 'assignees' | 'specs' | 'noteLabels';

// One list of what the board holds.
export function useBoardChoices(projectId: string, boardId: string, list: BoardList): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  return choices(picked(board, list));
}

// Target branches other tickets use, then the branches of the board's repository.
export function useBranchChoices(projectId: string, boardId: string): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  const branches = useQuery(branchesQuery(projectId, boardId));
  return choices(picked(board, 'targetBranches'), branches);
}

// Labels in use on the board, then the labels the dispatcher reads.
export function useTicketLabelChoices(projectId: string, boardId: string): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  const everywhere = useQuery(knownValuesQuery());
  const all = choices(picked(board, 'labels'), picked(everywhere, 'labelKeywords'));
  return { ...all, groups: modelGroups(everywhere.data, all.options) };
}

// Labels in use on the boards of a project, then the labels the dispatcher reads.
export function useProjectLabelChoices(projectId: string): Choices {
  const boards = useQuery(boardsQuery());
  const own = boards.data?.filter((board) => board.projectId === projectId) ?? [];
  const known = useQueries({
    queries: own.map((board) => boardKnownValuesQuery(projectId, board.id)),
  });
  const everywhere = useQuery(knownValuesQuery());
  // Choices stay unknown while the boards load.
  const listed: Source<readonly string[]> = boards.isPending
    ? { isError: false, data: undefined }
    : { isError: boards.isError, data: [] };
  const all = choices(
    listed,
    ...known.map((board) => picked(board, 'labels')),
    picked(everywhere, 'labelKeywords'),
  );
  const options = all.options && [...new Set(all.options)];
  return { ...all, options, groups: modelGroups(everywhere.data, options) };
}

export function useQuestionTagChoices(projectId: string): Choices {
  const project = useQuery(projectKnownValuesQuery(projectId));
  return choices(picked(project, 'questionTags'));
}

type KeyList = 'tickets' | 'questions';

// Keys of the project with their titles.
export function useKeyChoices(projectId: string, lists: readonly KeyList[]): Choices {
  const project = useQuery(projectKnownValuesQuery(projectId));
  return titled(...lists.map((list) => picked(project, list)));
}

export function knownKeysQuery() {
  return queryOptions({
    queryKey: knownValueKeys.keys,
    queryFn: async () => unwrap(await api.GET('/api/v1/known-keys')),
  });
}

// The newest keys of every project with their titles.
export function useEveryKeyChoices(lists: readonly KeyList[]): Choices {
  const keys = useQuery(knownKeysQuery());
  return titled(...lists.map((list) => picked(keys, list)));
}

type KnownList = 'labels' | 'models' | 'permissionModes' | 'tools';

export function useKnownChoices(list: KnownList): Choices {
  const everywhere = useQuery(knownValuesQuery());
  return choices(picked(everywhere, list));
}

// The Codex models of every account; unknown while loading and after a failed load.
export function useCodexModels(): readonly CodexModel[] | undefined {
  const everywhere = useQuery(knownValuesQuery());
  return everywhere.data?.codexModels;
}

export function useModelChoices(agent: 'claude' | 'codex'): Choices {
  const everywhere = useQuery(knownValuesQuery());
  if (agent === 'claude') return choices(picked(everywhere, 'models'));
  const models = everywhere.data?.codexModels;
  const listed = choices({
    isError: everywhere.isError,
    data: models?.map((model) => model.slug),
  });
  // without a list there is nothing to pick from, not even `default`
  if (!models?.length) return listed;
  return {
    ...listed,
    options: [...new Set(['default', ...models.map((model) => model.slug)])],
    hints: new Map(
      models.filter((model) => model.name !== model.slug).map((model) => [model.slug, model.name]),
    ),
  };
}
