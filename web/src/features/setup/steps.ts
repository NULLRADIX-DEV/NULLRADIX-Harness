import { useQuery, type UseQueryResult } from '@tanstack/react-query';
import { problemMessage } from '../../shared/api/problemMessage';
import {
  SETUP_STEPS,
  useInterfaceSettings,
  type SetupStep,
} from '../../shared/lib/interfaceSettings';
import type { PluginStatus } from '../../shared/query/plugin';
import { pluginQuery } from '../../shared/query/plugin';
import { DEFAULT_THEME, themesQuery, type ThemeList } from '../../shared/query/themes';
import {
  accountsQuery,
  codexCliQuery,
  usageQuery,
  type AccountList,
  type AccountStatus,
  type CodexCli,
} from '../accounts/queries';
import { boardsQuery, type Board } from '../boards/queries';

export type StepState = 'done' | 'open' | 'skipped' | 'loading';

export interface StepAction {
  label: string;
  to: string;
}

export interface SetupStepInfo {
  id: SetupStep;
  title: string;
  // what the step is for
  hint: string;
  state: StepState;
  // what is missing now, or why the check failed
  detail?: string;
  // where the step is done; none when it happens in place or cannot be done yet
  action?: StepAction;
  // label of the button that leaves the step out; none for a step that cannot be skipped
  skip?: string;
  // the check could not read its data
  failed: boolean;
}

export interface SetupSteps {
  steps: SetupStepInfo[];
  // steps still to do; a failed check counts, a check still loading does not
  open: number;
  // steps done or skipped
  finished: number;
  allDone: boolean;
}

// What a query gave: its data, or why it has none; neither while it loads.
export interface Reading<T> {
  data: T | undefined;
  error: string | null;
}

export interface SetupInput {
  accounts: Reading<AccountList>;
  usage: Reading<{ enabled: boolean; items: readonly AccountStatus[] }>;
  // read only while an enabled Codex account exists; a missing or failed read says nothing
  codexCli?: Reading<CodexCli> | undefined;
  plugin: Reading<PluginStatus>;
  boards: Reading<readonly Board[]>;
  themes: Reading<ThemeList>;
  skipped: readonly SetupStep[];
}

interface Verdict {
  state: StepState;
  detail?: string;
  action?: StepAction;
  failed?: boolean;
}

const TITLES: Readonly<Record<SetupStep, string>> = {
  account: 'Connect an account',
  plugin: 'Install the Claude plugin',
  board: 'Create a project and a board',
  repository: 'Link a repository',
  theme: 'Pick a look',
};

const HINTS: Readonly<Record<SetupStep, string>> = {
  account: 'Runs use the login of an account, Claude or ChatGPT with Codex. Add one and log in.',
  plugin: 'The plugin gives Claude Code the NULLRADIX tools and hooks. It goes into every account.',
  board: 'A board holds the tickets of a project. The first board creates its project too.',
  repository: 'Claude works in the folder of the repository on this machine, so a board needs it.',
  theme: 'Keep the built-in look or choose another theme.',
};

const SKIP_LABELS: Readonly<Partial<Record<SetupStep, string>>> = {
  plugin: 'Skip',
  board: 'Skip',
  repository: 'Skip',
  theme: 'Keep this look',
};

function failure(error: string): Verdict {
  return { state: 'open', detail: error, failed: true };
}

function plural(count: number, noun: string): string {
  return `${String(count)} ${noun}${count === 1 ? '' : 's'}`;
}

function accountBase({ accounts, usage }: SetupInput): Verdict {
  const open = { label: 'Open accounts', to: '/settings#accounts' };
  if (accounts.error !== null) return { ...failure(accounts.error), action: open };
  if (accounts.data === undefined) return { state: 'loading' };
  const usable = accounts.data.items.filter(
    (item) => (item.kind === 'claude' || item.kind === 'codex') && item.enabled,
  );
  if (usable.length === 0) {
    return { state: 'open', detail: 'No account is connected yet.', action: open };
  }
  if (usage.error !== null) return { ...failure(usage.error), action: open };
  if (usage.data === undefined) return { state: 'loading' };
  const { enabled, items } = usage.data;
  // only a reading that says so counts; the answer is empty while the usage is off
  const loggedOut = usable.every(
    (account) => items.find((status) => status.accountId === account.id)?.loggedIn === false,
  );
  if (enabled && loggedOut) {
    return {
      state: 'open',
      detail: 'No account is logged in yet.',
      action: { label: 'Log in', to: '/settings#accounts' },
    };
  }
  return { state: 'done' };
}

const CODEX_COMMAND: StepAction = {
  label: 'Set the Codex command',
  to: '/settings#dispatcher/claude',
};

function hasCodexAccount(accounts: Reading<AccountList>): boolean {
  return accounts.data?.items.some((item) => item.kind === 'codex' && item.enabled) ?? false;
}

// With a Codex account the CLI has to be there: a missing one stops the step, an old one is a note.
function accountVerdict(input: SetupInput): Verdict {
  const base = accountBase(input);
  const cli = input.codexCli?.data;
  if (cli === undefined || !hasCodexAccount(input.accounts)) return base;
  if (base.state === 'loading' || base.failed === true) return base;
  const before = base.state === 'open' && base.detail !== undefined ? ` ${base.detail}` : '';
  if (cli.status === 'not-found') {
    return {
      state: 'open',
      detail: `Codex CLI not found - install it or set its command.${before}`,
      action: CODEX_COMMAND,
    };
  }
  if (cli.status === 'failed') {
    const reason = cli.reason ?? 'no reason given';
    return {
      state: 'open',
      detail: `Codex CLI could not be checked: ${reason}.${before}`,
      action: CODEX_COMMAND,
    };
  }
  if (cli.status !== 'found' || cli.version == null) return base;
  const found = cli.outdated
    ? `Codex CLI ${cli.version} found, older than ${cli.minimum} - update it with codex update.`
    : `Codex CLI ${cli.version} found.`;
  return {
    ...base,
    detail: base.state === 'open' && base.detail !== undefined ? `${base.detail} ${found}` : found,
  };
}

function pluginVerdict({ plugin }: SetupInput): Verdict {
  if (plugin.error !== null) return failure(plugin.error);
  if (plugin.data === undefined) return { state: 'loading' };
  const { accounts } = plugin.data;
  if (accounts.length === 0) return { state: 'open', detail: 'No Claude folder was found.' };
  const behind = accounts.filter((account) => account.state !== 'current').length;
  if (behind === 0) return { state: 'done' };
  return {
    state: 'open',
    detail: `${plural(behind, 'account')} of ${String(accounts.length)} without the current plugin.`,
  };
}

function boardVerdict({ boards }: SetupInput): Verdict {
  const action = { label: 'New board', to: '/board?newBoard=1' };
  if (boards.error !== null) return { ...failure(boards.error), action };
  if (boards.data === undefined) return { state: 'loading' };
  return boards.data.length > 0 ? { state: 'done' } : { state: 'open', action };
}

function repositoryVerdict({ boards }: SetupInput): Verdict {
  if (boards.error !== null) return failure(boards.error);
  if (boards.data === undefined) return { state: 'loading' };
  if (boards.data.some((board) => typeof board.repositoryId === 'string')) return { state: 'done' };
  const [first] = boards.data;
  if (first === undefined) return { state: 'open', detail: 'Create a board first.' };
  const query = new URLSearchParams({ board: first.id, repository: '1' });
  return {
    state: 'open',
    detail: `${first.name} has no repository.`,
    action: { label: 'Link repository', to: `/board?${query.toString()}` },
  };
}

function themeVerdict({ themes }: SetupInput): Verdict {
  const action = { label: 'Choose a theme', to: '/settings#themes' };
  if (themes.error !== null) return { ...failure(themes.error), action };
  if (themes.data === undefined) return { state: 'loading' };
  return themes.data.active === DEFAULT_THEME ? { state: 'open', action } : { state: 'done' };
}

const VERDICTS: Readonly<Record<SetupStep, (input: SetupInput) => Verdict>> = {
  account: accountVerdict,
  plugin: pluginVerdict,
  board: boardVerdict,
  repository: repositoryVerdict,
  theme: themeVerdict,
};

function infoOf(id: SetupStep, input: SetupInput): SetupStepInfo {
  const verdict = VERDICTS[id](input);
  // a step the person left out stays out unless the data shows it done
  const left = verdict.state !== 'done' && input.skipped.includes(id);
  const skip = SKIP_LABELS[id];
  const info: SetupStepInfo = {
    id,
    title: TITLES[id],
    hint: HINTS[id],
    state: left ? 'skipped' : verdict.state,
    failed: !left && verdict.failed === true,
  };
  if (!left && verdict.detail !== undefined) info.detail = verdict.detail;
  if (verdict.state !== 'done' && verdict.action !== undefined) info.action = verdict.action;
  if (skip !== undefined && info.state === 'open') info.skip = skip;
  return info;
}

// The state of every step of the get started guide, from what the daemon reports.
export function setupSteps(input: SetupInput): SetupSteps {
  const steps = SETUP_STEPS.map((id) => infoOf(id, input));
  const open = steps.filter((step) => step.state === 'open').length;
  const finished = steps.filter((step) => step.state === 'done' || step.state === 'skipped').length;
  return { steps, open, finished, allDone: finished === steps.length };
}

function reading<T>(query: UseQueryResult<T>, fallback: string): Reading<T> {
  // an answer once read stays; only a read that never worked is an error
  if (query.data !== undefined) return { data: query.data, error: null };
  const error = query.isError ? (problemMessage(query.error, {}, fallback) ?? fallback) : null;
  return { data: undefined, error };
}

const USAGE_OFF: SetupInput['usage'] = { data: { enabled: false, items: [] }, error: null };

export interface SetupGuide extends SetupSteps {
  // asks again every check that failed
  retry: () => void;
}

// The steps of the guide; `enabled: false` reads nothing and shows what is cached.
export function useSetupSteps({ enabled = true }: { enabled?: boolean } = {}): SetupGuide {
  const accounts = useQuery({ ...accountsQuery(), enabled });
  // the usage route reads no login while the setting is off, so it is not asked then
  const { setupSkipped, claudeUsage } = useInterfaceSettings();
  const usage = useQuery({ ...usageQuery(), enabled: enabled && claudeUsage });
  const codexWanted = hasCodexAccount(reading(accounts, ''));
  const codexCli = useQuery({ ...codexCliQuery(), enabled: enabled && codexWanted });
  const plugin = useQuery({ ...pluginQuery(), enabled });
  const boards = useQuery({ ...boardsQuery(), enabled });
  const themes = useQuery({ ...themesQuery(), enabled });
  const steps = setupSteps({
    accounts: reading(accounts, 'Could not read the accounts.'),
    usage: claudeUsage ? reading(usage, 'Could not read the Claude logins.') : USAGE_OFF,
    codexCli: codexWanted ? reading(codexCli, 'Could not check the Codex CLI.') : undefined,
    plugin: reading(plugin, 'Could not read the plugin state.'),
    boards: reading(boards, 'Could not read the boards.'),
    themes: reading(themes, 'Could not read the themes.'),
    skipped: setupSkipped,
  });
  const retry = () => {
    for (const query of [accounts, usage, plugin, boards, themes]) {
      if (query.isError) void query.refetch();
    }
  };
  return { ...steps, retry };
}
