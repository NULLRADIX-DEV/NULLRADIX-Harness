import { GROUP } from './labels';

// The dispatcher form is one form; each sub-page shows some of its groups.
export interface DispatcherPage {
  id: string;
  label: string;
  hint: string;
  groups: readonly string[];
}

export const DISPATCHER_PAGES: readonly [DispatcherPage, ...DispatcherPage[]] = [
  {
    id: 'operation',
    label: 'Operation',
    hint: 'When the dispatcher runs and how many tickets it takes.',
    groups: [GROUP.operation, GROUP.autopilot],
  },
  {
    id: 'merging',
    label: 'Merge and worktrees',
    hint: 'How finished tickets are merged and how a worktree is prepared.',
    groups: [GROUP.merging, GROUP.worktreeSetup],
  },
  {
    id: 'profiles',
    label: 'Profiles and rules',
    hint: 'Model, effort and limits of a run, and which ticket gets which profile.',
    groups: [GROUP.profiles, GROUP.escalationLadder, GROUP.rules],
  },
  {
    id: 'accounts',
    label: 'Account choice',
    hint: 'How an account is picked among the allowed ones.',
    groups: [GROUP.accounts],
  },
  {
    id: 'research',
    label: 'Research and planning',
    hint: 'Read-only runs that answer open questions and plan tickets.',
    groups: [GROUP.research, GROUP.planning],
  },
  {
    id: 'claude',
    label: 'Claude call',
    hint: 'How the dispatcher calls Claude Code, and the confirmation for commands.',
    groups: [GROUP.claude, GROUP.confirmation],
  },
  {
    id: 'prompts',
    label: 'Prompts',
    hint: 'The instruction Claude gets for each kind of run.',
    groups: [GROUP.prompts],
  },
];

// The page an address names, or the first one.
export function shownPage(sub: string | undefined): string {
  return (DISPATCHER_PAGES.find((page) => page.id === sub) ?? DISPATCHER_PAGES[0]).id;
}

export function pageOfGroup(title: string): string | undefined {
  return DISPATCHER_PAGES.find((page) => page.groups.includes(title))?.id;
}

const FIELD_PAGES: readonly [RegExp, string][] = [
  [/^(worktreeSetup|joinWorktrees|mergeStrategy|reviewBeforeMerge)/, 'merging'],
  [/^(profiles|ladder|rules|defaultProfile|escalate|allowFable)/, 'profiles'],
  [/^account/, 'accounts'],
  [/^(research|planning)/, 'research'],
  [/^(claude|promptExtra)/, 'claude'],
  [/^prompts/, 'prompts'],
];

// The sub-page that holds a field of the form, by the name the daemon uses.
export function pageOfField(field: string): string {
  return FIELD_PAGES.find(([pattern]) => pattern.test(field))?.[1] ?? DISPATCHER_PAGES[0].id;
}
