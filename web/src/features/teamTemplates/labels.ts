// Texts of the team settings: shown there and found by the filter of the settings.
export const TEAM_LABEL = 'Teams';

export const TEAM_TEXT = {
  scope: 'Scope',
  byDefault: 'Team by default',
  templates: 'Team templates',
  newTemplate: 'New team template',
} as const;

export const TEAM_FIELD = {
  name: 'Name',
  isDefault: 'Default of this scope',
  maxRounds: 'Max rounds',
  budgetUsd: 'Budget in dollars',
  budgetTokens: 'Budget in tokens',
  orchestrator: 'Orchestrator',
  builders: 'Builders',
  reviewers: 'Reviewers',
  profile: 'Profile',
  focus: 'Focus',
  prompt: 'Custom prompt',
  addBuilder: 'Add builder',
  addReviewer: 'Add reviewer',
} as const;

export const GLOBAL_SCOPE = 'global';
export const GLOBAL_SCOPE_LABEL = 'All projects';

export const TEMPLATES_MAX = 50;
export const NAME_MAX = 40;
export const PROMPT_MAX = 20_000;
export const ROUNDS_MAX = 5;
export const BUILDERS_MAX = 4;
export const REVIEWERS_MAX = 3;
export const CENTS_MAX = 10_000_000;
export const TOKENS_MAX = 1_000_000_000_000;
export const RESERVED_NAME = 'single';

export const OWN_PROFILE = "Ticket's own profile";

export const CONFLICT_MESSAGE = 'Changed meanwhile.';
export const GONE_MESSAGE = 'This template no longer exists.';

// Texts for the codes of the template and settings routes.
export const PROBLEM_TEXT = {
  'team-template-last-default':
    'The global default cannot be deleted or dropped. Make another template the default first.',
  'team-template-limit': `A scope holds at most ${String(TEMPLATES_MAX)} templates. Delete one first.`,
  'team-template-name-taken': 'This scope already has a template with this name.',
  'team-template-not-found': GONE_MESSAGE,
  'decision-needs-person': 'Only a person can change team templates.',
} as const;

// Words of the settings that appear in the dialog or the list, for the filter.
export const TEAM_KEYWORDS = [
  'team',
  'agents',
  'orchestrator',
  'builder',
  'reviewer',
  'review',
  'rounds',
  'budget',
  'template',
  'default',
  'inherit',
  'project',
  'prompt',
  'profile',
  'focus',
  'correctness',
  'security',
  'custom',
  'Builder 1',
  'Builder 2',
  'Builder 3',
  'Builder 4',
  'Reviewer 1',
  'Reviewer 2',
  'Reviewer 3',
  'Max rounds 1 to 5',
] as const;
