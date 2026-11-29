import { STEP_UP_CODE_LABEL, STEP_UP_LABEL } from '../stepUp/labels';

// Texts of the dispatcher form, shown by the components and found by the settings filter.

export const GROUP = {
  operation: 'Operation',
  autopilot: 'Autopilot',
  merging: 'Merging',
  worktreeSetup: 'Worktree setup',
  profiles: 'Profiles',
  escalationLadder: 'Escalation ladder',
  rules: 'Rules',
  accounts: 'Accounts',
  research: 'Research',
  planning: 'Planning',
  claude: 'Claude',
  confirmation: 'Confirmation',
  prompts: 'Prompts',
} as const;

export const LABEL = {
  dispatcherOn: 'Dispatcher on',
  parallelTicketsWip: 'Parallel tickets (WIP)',
  windowFromHhMm: 'Window from (HH:MM)',
  windowToHhMm: 'Window to (HH:MM)',
  onlyTicketsWithLabel: 'Only tickets with label',
  neverTicketsWithLabel: 'Never tickets with label',
  attemptsPerTicket: 'Attempts per ticket',
  pauseAfterAUsageLimitMinutes: 'Pause after a usage limit (minutes)',
  autopilotOn: 'Autopilot on',
  autopilotExceptionLabel: 'Autopilot exception label',
  mergeSessionsPerConflict1To5: 'Merge sessions per conflict (1 to 5)',
  mergeStrategy: 'Merge strategy',
  waitForApprovalBeforeMerging: 'Wait for approval before merging',
  worktrees: 'Worktrees',
  setupTimeoutMinutes: 'Setup timeout (minutes)',
  defaultProfile: 'Default profile',
  escalateAfterAnAbort: 'Escalate after an abort',
  allowFable: 'Allow Fable',
  accountChoice: 'Account choice',
  accountFullFromPercent: 'Account full from (percent)',
  reserveFor5HoursPercentPoints: 'Reserve for 5 hours (percent points)',
  reserveForTheWeekPercentPoints: 'Reserve for the week (percent points)',
  noReserveWhen5HoursResetWithinMinutes: 'No reserve when 5 hours reset within (minutes)',
  researchNewQuestionsAutomatically: 'Research new questions automatically',
  parallelResearchRuns1To5: 'Parallel research runs (1 to 5)',
  automaticResearchRunsPerDay: 'Automatic research runs per day',
  researchProfile: 'Research profile',
  planTicketsThatNeedItAutomatically: 'Plan tickets that need it automatically',
  parallelPlanningRuns1To5: 'Parallel planning runs (1 to 5)',
  fillInTheAcceptanceWhilePlanning: 'Fill in the acceptance while planning',
  planningProfile: 'Planning profile',
  claudeCommand: 'Claude command',
  permissionMode: 'Permission mode',
  gitBashPathWindowsOnly: 'Git Bash path (Windows only)',
  allowedToolsOnePerLine: 'Allowed tools (one per line)',
  extraTextForEveryPrompt: 'Extra text for every prompt',
  dispatcherConfiguration: 'Dispatcher configuration',
} as const;

export const PROMPT = {
  kindOfRun: 'Kind of run',
  template: 'template',
  placeholders: 'Placeholders',
  requiredParts: 'Required parts',
  preview: 'Preview',
  ticketKey: 'Ticket key',
  questionKey: 'Question key',
} as const;

export const DISPATCHER_TEXTS: readonly string[] = [
  ...Object.values(GROUP),
  ...Object.values(LABEL),
  ...Object.values(PROMPT),
  STEP_UP_LABEL,
  STEP_UP_CODE_LABEL,
];
