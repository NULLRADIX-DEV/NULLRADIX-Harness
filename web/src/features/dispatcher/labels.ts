import { STEP_UP_CODE_LABEL, STEP_UP_LABEL } from '../stepUp/labels';

// Texts of the dispatcher form, shown by the components and found by the settings filter.

export const GROUP = {
  operation: 'Operation',
  autopilot: 'Autopilot',
  merging: 'Merging',
  worktreeSetup: 'Worktree setup',
  checks: 'Project checks',
  profiles: 'Profiles',
  levels: 'Levels',
  escalationLadder: 'Escalation ladder',
  rules: 'Rules',
  accounts: 'Accounts',
  research: 'Research',
  planning: 'Planning',
  estimator: 'Estimate',
  claude: 'Claude',
  confirmation: 'Confirmation',
  prompts: 'Prompts',
} as const;

export const LABEL = {
  operation: {
    dispatcherOn: 'Dispatcher on',
    parallelTicketsWip: 'Parallel tickets (WIP)',
    windowFromHhMm: 'Window from (HH:MM)',
    windowToHhMm: 'Window to (HH:MM)',
    onlyTicketsWithLabel: 'Only tickets with label',
    neverTicketsWithLabel: 'Never tickets with label',
    attemptsPerTicket: 'Attempts per ticket',
    pauseAfterAUsageLimitMinutes: 'Pause after a usage limit (minutes)',
  },
  autopilot: {
    autopilotOn: 'Autopilot on',
    autopilotExceptionLabel: 'Autopilot exception label',
    mergeSessionsPerConflict1To5: 'Merge sessions per conflict (1 to 5)',
  },
  merging: {
    mergeStrategy: 'Merge strategy',
    waitForApprovalBeforeMerging: 'Wait for approval before merging',
    worktrees: 'Worktrees',
  },
  worktreeSetup: {
    setupTimeoutMinutes: 'Setup timeout (minutes)',
  },
  checks: {},
  profiles: {
    thinking: 'Thinking',
    name: 'Name',
    model: 'Model',
    effort: 'Effort',
    turns: 'Turns',
    minutes: 'Minutes',
    accounts: 'Accounts',
    defaultProfile: 'Default profile',
    escalateAfterAnAbort: 'Escalate after an abort',
    allowFable: 'Allow Fable',
  },
  levels: {
    light: 'Light level profile',
    medium: 'Medium level profile',
    strong: 'Strong level profile',
  },
  escalationLadder: {},
  rules: {
    labels: 'Labels (any)',
    priorities: 'Priority',
    files: 'Files from',
    plan: 'Plan chars from',
    profile: 'Profile',
    accounts: 'Accounts',
  },
  accounts: {
    accountChoice: 'Account choice',
    accountFullFromPercent: 'Account full from (percent)',
    reserveFor5HoursPercentPoints: 'Reserve for 5 hours (percent points)',
    reserveForTheWeekPercentPoints: 'Reserve for the week (percent points)',
    noReserveWhen5HoursResetWithinMinutes: 'No reserve when 5 hours reset within (minutes)',
  },
  research: {
    researchNewQuestionsAutomatically: 'Research new questions automatically',
    parallelResearchRuns1To5: 'Parallel research runs (1 to 5)',
    automaticResearchRunsPerDay: 'Automatic research runs per day',
    researchProfile: 'Research profile',
  },
  planning: {
    planOnlyAutoTicketsThatNeedItAutomatically: 'Plan only Auto tickets that need it automatically',
    parallelPlanningRuns1To5: 'Parallel planning runs (1 to 5)',
    fillInTheAcceptanceWhilePlanning: 'Fill in the acceptance while planning',
    planningProfile: 'Planning profile',
  },
  estimator: {
    estimateBeforeTheBuild: 'Estimate before the build',
    estimatorAgent: 'Estimator agent',
    estimatorModel: 'Estimator model',
    estimatorEffort: 'Estimator effort',
    estimateTimeoutMinutes: 'Estimate time limit (minutes)',
    parallelEstimates1To5: 'Parallel estimates (1 to 5)',
    budgetBufferPercent: 'Budget buffer (percent)',
    similarTicketsNeeded: 'Similar tickets needed',
  },
  claude: {
    claudeCommand: 'Claude command',
    permissionMode: 'Permission mode',
    gitBashPathWindowsOnly: 'Git Bash path (Windows only)',
    allowedToolsOnePerLine: 'Allowed tools (one per line)',
    extraTextForEveryPrompt: 'Extra text for every prompt',
  },
  confirmation: {
    stepUp: STEP_UP_LABEL,
    code: STEP_UP_CODE_LABEL,
  },
  prompts: {
    kindOfRun: 'Kind of run',
    template: 'template',
    placeholders: 'Placeholders',
    requiredParts: 'Required parts',
    preview: 'Preview',
    ticketKey: 'Ticket key',
    questionKey: 'Question key',
  },
} as const satisfies Record<keyof typeof GROUP, Record<string, string>>;

export const FORM_LABEL = 'Dispatcher configuration';
