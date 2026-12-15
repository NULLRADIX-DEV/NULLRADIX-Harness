import { DOCUMENT_ICON } from '../settings/icons';
import { GROUP, LABEL } from './labels';

type GroupKey = keyof typeof GROUP;

// The dispatcher form is one form; each sub-page shows some of its groups.
export interface DispatcherPage {
  id: string;
  label: string;
  hint: string;
  // path of a 24px line icon in the navigation
  icon: string;
  groups: readonly string[];
  // what the filter finds on the page: group titles and field labels
  texts: readonly string[];
  // false for a page whose groups save on their own, outside of the form
  form: boolean;
}

function page(
  def: { id: string; label: string; hint: string; icon: string; form?: boolean },
  groups: readonly [GroupKey, ...GroupKey[]],
): DispatcherPage {
  return {
    ...def,
    form: def.form ?? true,
    groups: groups.map((key) => GROUP[key]),
    texts: groups.flatMap((key) => [GROUP[key], ...Object.values<string>(LABEL[key])]),
  };
}

export const DISPATCHER_PAGES: readonly [DispatcherPage, ...DispatcherPage[]] = [
  page(
    {
      id: 'operation',
      label: 'Operation',
      hint: 'When the dispatcher runs and how many tickets it takes.',
      icon: 'M12 3v8M7.1 6.3a7 7 0 1 0 9.8 0',
    },
    ['operation', 'autopilot'],
  ),
  page(
    {
      id: 'merging',
      label: 'Merge and worktrees',
      hint: 'How a worktree is prepared, checked and merged.',
      icon: 'M7 4v4a5 5 0 0 0 5 5h0a5 5 0 0 1 5 5v2M17 4v4a5 5 0 0 1-5 5M4 7l3-3 3 3M14 7l3-3 3 3',
    },
    ['merging', 'worktreeSetup', 'checks'],
  ),
  page(
    {
      id: 'profiles',
      label: 'Profiles and rules',
      hint: 'Model, effort and limits of a run, and which ticket gets which profile.',
      icon: 'M3 4h6v5H3zM15 15h6v5h-6zM15 4h6v5h-6zM6 9v8h9M9 6.5h6',
    },
    ['profiles', 'levels', 'escalationLadder', 'rules'],
  ),
  page(
    {
      id: 'accounts',
      label: 'Account choice',
      hint: 'How an account is picked among the allowed ones.',
      icon: 'M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM2 21v-1a6 6 0 0 1 6-6h2a6 6 0 0 1 6 6v1M16 3.1a4 4 0 0 1 0 7.8M22 21v-1a6 6 0 0 0-4-5.7',
    },
    ['accounts'],
  ),
  page(
    {
      id: 'research',
      label: 'Research and planning',
      hint: 'Read-only runs that answer open questions and plan tickets, and the estimate before the build.',
      icon: 'M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM21 21l-4.3-4.3',
    },
    ['research', 'planning', 'estimator'],
  ),
  page(
    {
      id: 'claude',
      label: 'Claude call',
      hint: 'How the dispatcher calls Claude Code and Codex, and the confirmation for commands.',
      icon: 'M4 5h16v14H4zM8 10l3 2-3 2M13 14h3',
    },
    ['claude', 'codex', 'confirmation'],
  ),
  page(
    {
      id: 'prompts',
      label: 'Prompts',
      hint: 'The instruction Claude gets for each kind of run.',
      icon: DOCUMENT_ICON,
      form: false,
    },
    ['prompts'],
  ),
];

// The page an address names, or the first one.
export function shownPage(sub: string | undefined): DispatcherPage {
  return DISPATCHER_PAGES.find((candidate) => candidate.id === sub) ?? DISPATCHER_PAGES[0];
}

export function pageOfGroup(title: string): string | undefined {
  return DISPATCHER_PAGES.find((candidate) => candidate.groups.includes(title))?.id;
}

const FIELD_PAGES: readonly [RegExp, string][] = [
  [/^(worktreeSetup|checks|joinWorktrees|mergeStrategy|reviewBeforeMerge)/, 'merging'],
  [/^(profiles|levels|ladder|rules|defaultProfile|escalate|allowFable)/, 'profiles'],
  [/^account/, 'accounts'],
  [/^(research|planning|estimator)/, 'research'],
  [/^(claude|codex|promptExtra)/, 'claude'],
  [/^prompts/, 'prompts'],
];

// The sub-page with a field of the form, by the name the daemon uses.
export function pageOfField(field: string): string {
  return FIELD_PAGES.find(([pattern]) => pattern.test(field))?.[1] ?? DISPATCHER_PAGES[0].id;
}

// The first page, in the order of the navigation, with one of the fields.
export function firstPageOf(fields: readonly string[]): string | undefined {
  const pages = new Set(fields.map(pageOfField));
  return DISPATCHER_PAGES.find((candidate) => pages.has(candidate.id))?.id;
}
