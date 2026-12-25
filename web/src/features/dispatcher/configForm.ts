import type { CodexModel } from '../knownValues/queries';
import type { DispatcherConfig, ProfileDto, RuleDto } from './queries';

export const EFFORT_LEVELS = ['low', 'medium', 'high', 'xhigh', 'max'] as const;

export type Agent = NonNullable<ProfileDto['agent']>;

// A Codex model has the levels it lists; one that lists none, or no listed one, has them all.
export function effortLevels(
  agent: Agent,
  model: string,
  catalog: readonly CodexModel[] | undefined,
): readonly string[] {
  const listed =
    agent === 'codex' ? catalog?.find((entry) => entry.slug === model.trim()) : undefined;
  if (listed === undefined || listed.efforts.length === 0) return EFFORT_LEVELS;
  return EFFORT_LEVELS.filter((level) => listed.efforts.includes(level));
}

// What to say about a level; nothing while the list of Codex models is unknown.
function effortNotes(
  agent: Agent,
  model: string,
  catalog: readonly CodexModel[] | undefined,
  level: string,
): string[] {
  if (catalog === undefined) return [];
  const notes: string[] = [];
  if (!effortLevels(agent, model, catalog).includes(level)) {
    notes.push('not supported by the model');
  }
  // Codex keeps `max` only for a model that lists it
  const kept = catalog.some(
    (entry) => entry.slug === model.trim() && entry.efforts.includes('max'),
  );
  if (agent === 'codex' && level === 'max' && !kept) notes.push('runs as xhigh');
  return notes;
}

function noted(text: string, notes: readonly string[]): string {
  return notes.length === 0 ? text : `${text} (${notes.join(', ')})`;
}

// Default first, with the level a Codex run inherits; a stored level the model lacks stays listed.
export function effortOptions(
  agent: Agent,
  model: string,
  catalog: readonly CodexModel[] | undefined,
  current: string,
  inherited = '',
): { value: string; label: string }[] {
  const levels = effortLevels(agent, model, catalog);
  const listed = current === '' || levels.includes(current) ? levels : [...levels, current];
  const fallback =
    agent === 'codex' && inherited !== ''
      ? noted('Default', [inherited, ...effortNotes(agent, model, catalog, inherited)])
      : 'Default';
  return [
    { value: '', label: fallback },
    ...listed.map((level) => ({
      value: level,
      label: noted(level, effortNotes(agent, model, catalog, level)),
    })),
  ];
}

export const UNLISTED_MODEL = 'Not in the list of Codex models.';

// A typed Codex model no list knows; without a list nothing can tell.
export function unlistedModel(
  agent: Agent,
  model: string,
  catalog: readonly CodexModel[] | undefined,
): boolean {
  const slug = model.trim();
  if (agent !== 'codex' || slug === '' || slug === 'default') return false;
  if (catalog === undefined || catalog.length === 0) return false;
  return !catalog.some((entry) => entry.slug === slug);
}

// What a profile keeps of its model, effort and accounts when its agent changes.
export function withAgent(
  fields: { model: string; effort: string; accounts: string[] },
  agent: Agent,
  kinds: ReadonlyMap<string, string>,
): { model: string; effort: string; accounts: string[] } {
  return {
    // the model names of one agent mean nothing to the other
    model: '',
    effort: EFFORT_LEVELS.some((level) => level === fields.effort) ? fields.effort : '',
    accounts: onlyOf(fields.accounts, agent, kinds),
  };
}

// The accounts of the agent; one the list does not know cannot be shown to fit.
export function onlyOf(
  slugs: readonly string[],
  agent: Agent,
  kinds: ReadonlyMap<string, string>,
): string[] {
  return slugs.filter((slug) => kinds.get(slug) === agent);
}

// A changed agent leaves the rules of the profile without the accounts of the other kind.
export function dropForeignAccounts(
  form: DispatcherForm,
  profile: string,
  agent: Agent,
  kinds: ReadonlyMap<string, string>,
): DispatcherForm {
  return {
    ...form,
    rules: form.rules.map((rule) =>
      rule.profile.trim() === profile
        ? { ...rule, accounts: onlyOf(rule.accounts, agent, kinds) }
        : rule,
    ),
  };
}

// Numbers and lists stay text while typing; half-typed input never breaks the form.
export interface ProfileRow {
  key: number;
  // Stored id; new rows have none and the daemon gives them one.
  id: string | null;
  name: string;
  // The name references to this profile currently use; a rename carries them along.
  ref: string;
  agent: NonNullable<ProfileDto['agent']>;
  thinking: NonNullable<ProfileDto['thinking']>;
  // Name of the fallback profile; empty means none.
  fallback: string;
  model: string;
  effort: string;
  maxTurns: string;
  timeoutMinutes: string;
  accounts: string[];
}

export interface RuleRow {
  key: number;
  id: string | null;
  labels: string;
  priorities: string;
  filesMin: string;
  planMinChars: string;
  profile: string;
  accounts: string[];
}

export interface LadderStep {
  key: number;
  profile: string;
}

export interface SetupRow {
  key: number;
  cwd: string;
  run: string;
}

export interface CheckRow {
  key: number;
  cwd: string;
  run: string;
  required: boolean;
  timeoutMinutes: string;
}

export const CHECK_TIMEOUT_MAX = 240;

export interface DispatcherForm {
  enabled: boolean;
  wip: string;
  from: string;
  to: string;
  optInLabel: string;
  optOutLabel: string;
  maxAttempts: string;
  pauseMinutesOnLimit: string;
  mergeStrategy: 'merge' | 'squash';
  reviewBeforeMerge: boolean;
  joinWorktrees: 'none' | 'same-spec';
  worktreeSetup: SetupRow[];
  worktreeSetupTimeoutMinutes: string;
  checks: CheckRow[];
  profiles: ProfileRow[];
  // Profile name of each level; empty means none.
  levels: { light: string; medium: string; strong: string };
  defaultProfile: string;
  escalate: boolean;
  allowFable: boolean;
  ladder: LadderStep[];
  rules: RuleRow[];
  accountStrategy: 'most-free' | 'order';
  accountLimitPercent: string;
  accountReserveFiveHour: string;
  accountReserveWeek: string;
  accountResetGraceMinutes: string;
  researchAuto: boolean;
  researchWip: string;
  researchMaxPerDay: string;
  researchProfile: string;
  planningAuto: boolean;
  planningWip: string;
  planningAcceptance: boolean;
  planningProfile: string;
  estimatorEnabled: boolean;
  estimatorAgent: NonNullable<ProfileDto['agent']>;
  estimatorModel: string;
  estimatorEffort: string;
  estimatorTimeoutMinutes: string;
  estimatorWip: string;
  estimatorBufferPercent: string;
  estimatorSimilarMin: string;
  autopilotEnabled: boolean;
  autopilotExceptLabel: string;
  autopilotMaxMergeSessions: string;
  command: string;
  permissionMode: string;
  gitBashPath: string;
  allowedTools: string;
  codexCommand: string;
  codexModel: string;
  codexEffort: string;
  codexExtraArgs: string;
  promptExtra: string;
}

// What the daemon uses when a config has no estimator block.
export const ESTIMATOR_DEFAULTS = {
  enabled: true,
  agent: 'claude',
  model: 'haiku',
  timeoutMinutes: 3,
  wip: 2,
  bufferPercent: 150,
  similarMin: 5,
} as const;

// What the daemon uses when a config has no codex block.
const CODEX_DEFAULTS: NonNullable<DispatcherConfig['codex']> = {
  command: 'codex',
  model: 'default',
  extraArgs: [],
};

export type FieldErrors = Readonly<Record<string, string>>;

const text = (value: string | number | null | undefined): string =>
  value === null || value === undefined ? '' : String(value);

const list = (value: string, separator: RegExp): string[] =>
  value
    .split(separator)
    .map((part) => part.trim())
    .filter((part) => part !== '');

const optional = (value: string): string | null => (value.trim() === '' ? null : value.trim());

const number = (value: string): number => (value.trim() === '' ? Number.NaN : Number(value));

export function toForm(config: DispatcherConfig): DispatcherForm {
  const estimator: NonNullable<DispatcherConfig['estimator']> =
    config.estimator ?? ESTIMATOR_DEFAULTS;
  const codex = config.codex ?? CODEX_DEFAULTS;
  return {
    enabled: config.enabled,
    wip: text(config.wip),
    from: config.window?.from ?? '',
    to: config.window?.to ?? '',
    optInLabel: text(config.optInLabel),
    optOutLabel: text(config.optOutLabel),
    maxAttempts: text(config.maxAttempts),
    pauseMinutesOnLimit: text(config.pauseMinutesOnLimit),
    mergeStrategy: config.mergeStrategy,
    reviewBeforeMerge: config.reviewBeforeMerge,
    joinWorktrees: config.joinWorktrees,
    worktreeSetup: config.worktreeSetup.map((step, key) => ({ key, cwd: step.cwd, run: step.run })),
    worktreeSetupTimeoutMinutes: text(config.worktreeSetupTimeoutMinutes),
    checks: config.checks.map((step, key) => ({
      key,
      cwd: step.cwd,
      run: step.run,
      required: step.required,
      timeoutMinutes: text(step.timeoutMinutes),
    })),
    profiles: config.profiles.map((profile, key) => ({
      key,
      id: profile.id ?? null,
      name: profile.name,
      ref: profile.name,
      agent: profile.agent ?? 'claude',
      thinking: profile.thinking ?? 'default',
      fallback: text(profile.fallback),
      model: text(profile.model),
      effort: text(profile.effort),
      maxTurns: text(profile.maxTurns),
      timeoutMinutes: text(profile.timeoutMinutes),
      accounts: profile.accounts,
    })),
    levels: {
      light: text(config.levels?.light),
      medium: text(config.levels?.medium),
      strong: text(config.levels?.strong),
    },
    defaultProfile: config.defaultProfile,
    escalate: config.escalate,
    allowFable: config.allowFable,
    ladder: config.ladder.map((profile, key) => ({ key, profile })),
    rules: config.rules.map((rule, key) => ({
      key,
      id: rule.id ?? null,
      labels: (rule.when.labels ?? []).join(', '),
      priorities: (rule.when.priorities ?? []).join(', '),
      filesMin: text(rule.when.filesMin),
      planMinChars: text(rule.when.planMinChars),
      profile: rule.profile,
      accounts: rule.accounts,
    })),
    accountStrategy: config.accountStrategy,
    accountLimitPercent: text(config.accountLimitPercent),
    accountReserveFiveHour: text(config.accountReserveFiveHour),
    accountReserveWeek: text(config.accountReserveWeek),
    accountResetGraceMinutes: text(config.accountResetGraceMinutes),
    researchAuto: config.research.auto,
    researchWip: text(config.research.wip),
    researchMaxPerDay: text(config.research.maxPerDay),
    researchProfile: text(config.research.profile),
    planningAuto: config.planning.auto,
    planningWip: text(config.planning.wip),
    planningAcceptance: config.planning.acceptance,
    planningProfile: text(config.planning.profile),
    estimatorEnabled: estimator.enabled,
    estimatorAgent: estimator.agent,
    estimatorModel: text(estimator.model),
    estimatorEffort: text(estimator.effort),
    estimatorTimeoutMinutes: text(estimator.timeoutMinutes),
    estimatorWip: text(estimator.wip),
    estimatorBufferPercent: text(estimator.bufferPercent),
    estimatorSimilarMin: text(estimator.similarMin),
    autopilotEnabled: config.autopilot.enabled,
    autopilotExceptLabel: text(config.autopilot.exceptLabel),
    autopilotMaxMergeSessions: text(config.autopilot.maxMergeSessions),
    command: config.claude.command,
    permissionMode: text(config.claude.permissionMode),
    gitBashPath: text(config.claude.gitBashPath),
    allowedTools: config.claude.allowedTools.join('\n'),
    codexCommand: codex.command,
    codexModel: text(codex.model),
    codexEffort: text(codex.effort),
    codexExtraArgs: codex.extraArgs.join('\n'),
    promptExtra: config.promptExtra,
  };
}

function profileOf(row: ProfileRow): ProfileDto {
  return {
    ...(row.id === null ? {} : { id: row.id }),
    name: row.name.trim(),
    agent: row.agent,
    thinking: row.thinking,
    fallback: optional(row.fallback),
    model: optional(row.model),
    effort: optional(row.effort),
    maxTurns: number(row.maxTurns),
    timeoutMinutes: number(row.timeoutMinutes),
    accounts: row.accounts,
  };
}

function ruleOf(row: RuleRow): RuleDto {
  return {
    ...(row.id === null ? {} : { id: row.id }),
    when: {
      labels: row.labels.trim() === '' ? null : list(row.labels, /,/),
      priorities: row.priorities.trim() === '' ? null : list(row.priorities, /,/),
      filesMin: row.filesMin.trim() === '' ? null : number(row.filesMin),
      planMinChars: row.planMinChars.trim() === '' ? null : number(row.planMinChars),
    },
    profile: row.profile.trim(),
    accounts: row.accounts,
  };
}

// What the form does not edit, like prompts and Claude limits, stays as `base` has it.
export function toConfig(form: DispatcherForm, base: DispatcherConfig): DispatcherConfig {
  const window =
    form.from.trim() === '' && form.to.trim() === ''
      ? null
      : { from: form.from.trim(), to: form.to.trim() };
  return {
    ...base,
    enabled: form.enabled,
    wip: number(form.wip),
    window,
    optInLabel: optional(form.optInLabel),
    optOutLabel: optional(form.optOutLabel),
    maxAttempts: number(form.maxAttempts),
    pauseMinutesOnLimit: number(form.pauseMinutesOnLimit),
    promptExtra: form.promptExtra,
    mergeStrategy: form.mergeStrategy,
    reviewBeforeMerge: form.reviewBeforeMerge,
    joinWorktrees: form.joinWorktrees,
    worktreeSetup: form.worktreeSetup.map((row) => ({
      cwd: row.cwd.trim() === '' ? '.' : row.cwd.trim(),
      run: row.run.trim(),
    })),
    worktreeSetupTimeoutMinutes: number(form.worktreeSetupTimeoutMinutes),
    checks: form.checks.map((row) => ({
      cwd: row.cwd.trim() === '' ? '.' : row.cwd.trim(),
      run: row.run.trim(),
      required: row.required,
      timeoutMinutes: number(row.timeoutMinutes),
    })),
    claude: {
      ...base.claude,
      command: form.command.trim() === '' ? 'claude' : form.command.trim(),
      permissionMode: optional(form.permissionMode),
      gitBashPath: optional(form.gitBashPath),
      allowedTools: list(form.allowedTools, /\n/),
    },
    codex: {
      ...base.codex,
      command: form.codexCommand.trim() === '' ? 'codex' : form.codexCommand.trim(),
      model: optional(form.codexModel),
      effort: optional(form.codexEffort),
      extraArgs: list(form.codexExtraArgs, /\n/),
    },
    profiles: form.profiles.map(profileOf),
    levels: {
      ...base.levels,
      light: optional(form.levels.light),
      medium: optional(form.levels.medium),
      strong: optional(form.levels.strong),
    },
    defaultProfile: form.defaultProfile.trim(),
    rules: form.rules.map(ruleOf),
    escalate: form.escalate,
    ladder: form.ladder.map((step) => step.profile.trim()),
    allowFable: form.allowFable,
    research: {
      auto: form.researchAuto,
      wip: number(form.researchWip),
      maxPerDay: number(form.researchMaxPerDay),
      profile: optional(form.researchProfile),
    },
    planning: {
      auto: form.planningAuto,
      wip: number(form.planningWip),
      acceptance: form.planningAcceptance,
      profile: optional(form.planningProfile),
    },
    estimator: {
      ...base.estimator,
      enabled: form.estimatorEnabled,
      agent: form.estimatorAgent,
      model: optional(form.estimatorModel),
      effort: optional(form.estimatorEffort),
      timeoutMinutes: number(form.estimatorTimeoutMinutes),
      wip: number(form.estimatorWip),
      bufferPercent: number(form.estimatorBufferPercent),
      similarMin: number(form.estimatorSimilarMin),
    },
    autopilot: {
      enabled: form.autopilotEnabled,
      exceptLabel: optional(form.autopilotExceptLabel),
      maxMergeSessions: number(form.autopilotMaxMergeSessions),
    },
    accountStrategy: form.accountStrategy,
    accountLimitPercent: number(form.accountLimitPercent),
    accountReserveFiveHour: number(form.accountReserveFiveHour),
    accountReserveWeek: number(form.accountReserveWeek),
    accountResetGraceMinutes: number(form.accountResetGraceMinutes),
  };
}

function wholeNumber(value: string, min: number, max?: number): string | null {
  const trimmed = value.trim();
  const parsed = Number(trimmed);
  const inside = Number.isInteger(parsed) && parsed >= min && (max === undefined || parsed <= max);
  if (trimmed !== '' && inside) return null;
  return max === undefined
    ? `Enter a whole number from ${String(min)}.`
    : `Enter a whole number from ${String(min)} to ${String(max)}.`;
}

// The checks the daemon repeats; the same field paths come back from it.
export function checkForm(form: DispatcherForm): Record<string, string> {
  const errors: Record<string, string> = {};
  const whole = (path: string, value: string, min: number, max?: number) => {
    const problem = wholeNumber(value, min, max);
    if (problem !== null) errors[path] = problem;
  };
  const optionalNumber = (path: string, value: string, min: number) => {
    if (value.trim() !== '') whole(path, value, min);
  };
  whole('wip', form.wip, 0);
  whole('maxAttempts', form.maxAttempts, 1);
  whole('pauseMinutesOnLimit', form.pauseMinutesOnLimit, 1);
  whole('worktreeSetupTimeoutMinutes', form.worktreeSetupTimeoutMinutes, 1);
  whole('accountLimitPercent', form.accountLimitPercent, 50, 100);
  whole('accountReserveFiveHour', form.accountReserveFiveHour, 0, 50);
  whole('accountReserveWeek', form.accountReserveWeek, 0, 50);
  whole('accountResetGraceMinutes', form.accountResetGraceMinutes, 0, 300);
  whole('research.wip', form.researchWip, 1, 5);
  whole('research.maxPerDay', form.researchMaxPerDay, 1);
  whole('planning.wip', form.planningWip, 1, 5);
  whole('estimator.timeoutMinutes', form.estimatorTimeoutMinutes, 1, 30);
  whole('estimator.wip', form.estimatorWip, 1, 5);
  whole('estimator.bufferPercent', form.estimatorBufferPercent, 100, 400);
  whole('estimator.similarMin', form.estimatorSimilarMin, 1, 50);
  whole('autopilot.maxMergeSessions', form.autopilotMaxMergeSessions, 1, 5);
  if (form.defaultProfile.trim() === '') errors['defaultProfile'] = 'Pick a profile.';
  const oneTime = form.from.trim() === '' || form.to.trim() === '';
  if (oneTime && form.from.trim() !== form.to.trim()) {
    errors['window'] = 'Fill in both times, or leave both empty.';
  }
  const names = new Set<string>();
  form.profiles.forEach((profile, at) => {
    const name = profile.name.trim();
    if (name === '') errors[`profiles[${String(at)}].name`] = 'A profile needs a name.';
    else if (names.has(name))
      errors[`profiles[${String(at)}].name`] = 'Another profile has this name.';
    names.add(name);
    whole(`profiles[${String(at)}].maxTurns`, profile.maxTurns, 1);
    whole(`profiles[${String(at)}].timeoutMinutes`, profile.timeoutMinutes, 1);
  });
  form.rules.forEach((rule, at) => {
    const path = `rules[${String(at)}]`;
    optionalNumber(`${path}.when.filesMin`, rule.filesMin, 1);
    optionalNumber(`${path}.when.planMinChars`, rule.planMinChars, 1);
    const none =
      rule.labels.trim() === '' &&
      rule.priorities.trim() === '' &&
      rule.filesMin.trim() === '' &&
      rule.planMinChars.trim() === '';
    if (none) errors[`${path}.when`] = 'Set at least one condition.';
    if (rule.profile.trim() === '') errors[`${path}.profile`] = 'Pick a profile.';
  });
  form.ladder.forEach((step, at) => {
    if (step.profile.trim() === '') errors[`ladder[${String(at)}]`] = 'Pick a profile.';
  });
  form.worktreeSetup.forEach((step, at) => {
    const path = `worktreeSetup[${String(at)}]`;
    if (step.run.trim() === '') errors[`${path}.run`] = 'Enter a command.';
    const problem = folderProblem(step.cwd);
    if (problem !== null) errors[`${path}.cwd`] = problem;
  });
  form.checks.forEach((step, at) => {
    const path = `checks[${String(at)}]`;
    if (step.run.trim() === '') errors[`${path}.run`] = 'Enter a command.';
    const problem = folderProblem(step.cwd);
    if (problem !== null) errors[`${path}.cwd`] = problem;
    whole(`${path}.timeoutMinutes`, step.timeoutMinutes, 1, CHECK_TIMEOUT_MAX);
  });
  return errors;
}

const nextKey = (rows: readonly { key: number }[]): number =>
  rows.reduce((highest, row) => Math.max(highest, row.key), -1) + 1;

// References to a profile are names; a rename or removal has to follow them everywhere.
function retarget(form: DispatcherForm, from: string, to: string): DispatcherForm {
  if (from === '') return form;
  const follow = (name: string) => (name.trim() === from ? to : name);
  return {
    ...form,
    defaultProfile: follow(form.defaultProfile),
    researchProfile: follow(form.researchProfile),
    planningProfile: follow(form.planningProfile),
    levels: {
      light: follow(form.levels.light),
      medium: follow(form.levels.medium),
      strong: follow(form.levels.strong),
    },
    profiles: form.profiles.map((profile) => ({ ...profile, fallback: follow(profile.fallback) })),
    rules: form.rules.map((rule) => ({ ...rule, profile: follow(rule.profile) })),
    ladder: form.ladder.map((step) => ({ ...step, profile: follow(step.profile) })),
  };
}

export function changeProfile(
  form: DispatcherForm,
  key: number,
  patch: Partial<Omit<ProfileRow, 'key'>>,
): DispatcherForm {
  const before = form.profiles.find((profile) => profile.key === key);
  const changed = {
    ...form,
    profiles: form.profiles.map((profile) =>
      profile.key === key ? { ...profile, ...patch } : profile,
    ),
  };
  const target = patch.name?.trim() ?? '';
  if (before === undefined || target === '') return changed;
  const followed = retarget(changed, before.ref, target);
  return {
    ...followed,
    profiles: followed.profiles.map((profile) =>
      profile.key === key ? { ...profile, ref: target } : profile,
    ),
  };
}

export function addProfile(form: DispatcherForm, defaults: DispatcherConfig): DispatcherForm {
  const row: ProfileRow = {
    key: nextKey(form.profiles),
    id: null,
    name: '',
    ref: '',
    agent: 'claude',
    thinking: 'default',
    fallback: '',
    model: text(defaults.claude.model),
    effort: text(defaults.claude.effort),
    maxTurns: text(defaults.claude.maxTurns),
    timeoutMinutes: text(defaults.claude.timeoutMinutes),
    accounts: [],
  };
  return { ...form, profiles: [...form.profiles, row] };
}

// A removed profile leaves its references empty and off the ladder.
export function removeProfile(form: DispatcherForm, key: number): DispatcherForm {
  const gone = form.profiles.find((profile) => profile.key === key);
  const rest = { ...form, profiles: form.profiles.filter((profile) => profile.key !== key) };
  if (gone === undefined) return form;
  const cleared = retarget(rest, gone.ref, '');
  return { ...cleared, ladder: cleared.ladder.filter((step) => step.profile !== '') };
}

function moved<T>(items: readonly T[], from: number, to: number): T[] {
  if (from === to || from < 0 || to < 0 || from >= items.length || to >= items.length) {
    return [...items];
  }
  const next = [...items];
  const [item] = next.splice(from, 1);
  if (item !== undefined) next.splice(to, 0, item);
  return next;
}

export function moveProfile(form: DispatcherForm, from: number, to: number): DispatcherForm {
  return { ...form, profiles: moved(form.profiles, from, to) };
}

export function moveRule(form: DispatcherForm, from: number, to: number): DispatcherForm {
  return { ...form, rules: moved(form.rules, from, to) };
}

export function moveLadderStep(form: DispatcherForm, from: number, to: number): DispatcherForm {
  return { ...form, ladder: moved(form.ladder, from, to) };
}

export function addLadderStep(form: DispatcherForm): DispatcherForm {
  const taken = new Set(form.ladder.map((step) => step.profile));
  const next = form.profiles.find(
    (profile) => profile.name.trim() !== '' && !taken.has(profile.name.trim()),
  );
  const step: LadderStep = { key: nextKey(form.ladder), profile: next?.name.trim() ?? '' };
  return { ...form, ladder: [...form.ladder, step] };
}

export function addRule(form: DispatcherForm): DispatcherForm {
  const row: RuleRow = {
    key: nextKey(form.rules),
    id: null,
    labels: '',
    priorities: '',
    filesMin: '',
    planMinChars: '',
    profile: form.defaultProfile,
    accounts: [],
  };
  return { ...form, rules: [...form.rules, row] };
}

// A setup step runs inside the worktree; its folder is relative and stays below the root.
export function folderProblem(cwd: string): string | null {
  const path = cwd.trim().replaceAll('\\', '/');
  if (path.startsWith('/') || /^[A-Za-z]:/.test(path)) return 'Use a folder inside the worktree.';
  if (path.split('/').includes('..')) return 'The folder must not leave the worktree.';
  return null;
}

export function addSetupStep(form: DispatcherForm): DispatcherForm {
  const row: SetupRow = { key: nextKey(form.worktreeSetup), cwd: '', run: '' };
  return { ...form, worktreeSetup: [...form.worktreeSetup, row] };
}

export function moveSetupStep(form: DispatcherForm, from: number, to: number): DispatcherForm {
  return { ...form, worktreeSetup: moved(form.worktreeSetup, from, to) };
}

// New checks are required with a quarter of an hour, like a typical test run.
export function addCheckStep(form: DispatcherForm): DispatcherForm {
  const row: CheckRow = {
    key: nextKey(form.checks),
    cwd: '',
    run: '',
    required: true,
    timeoutMinutes: '15',
  };
  return { ...form, checks: [...form.checks, row] };
}

export function moveCheckStep(form: DispatcherForm, from: number, to: number): DispatcherForm {
  return { ...form, checks: moved(form.checks, from, to) };
}
