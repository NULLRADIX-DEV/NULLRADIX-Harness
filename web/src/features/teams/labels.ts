import type { RunTeam, TeamCard, TeamState } from './queries';

// The seat of a run or a member, as far as a label needs it.
export type Seat = Pick<RunTeam, 'role' | 'slot' | 'step'> & {
  part?: number | null | undefined;
  focus?: RunTeam['focus'] | undefined;
};

export const ROLE_NAMES = {
  orchestrator: 'Orchestrator',
  builder: 'Builder',
  reviewer: 'Reviewer',
} as const;

// A role, or one seat of it counted from 1; the orchestrator has one seat.
export function seatName(role: keyof typeof ROLE_NAMES, slot?: number | null): string {
  if (slot === null || slot === undefined || role === 'orchestrator') return ROLE_NAMES[role];
  return `${ROLE_NAMES[role]} ${String(slot + 1)}`;
}

// What a member run is doing, as the lists of runs say it.
export function roleLabel(seat: Seat): string {
  switch (seat.role) {
    case 'orchestrator':
      return seat.step === 'merge' ? 'Resolving' : 'Orchestrating';
    case 'builder':
      return `${seat.step === 'fix' ? 'Fixing' : 'Building'} ${String((seat.part ?? seat.slot) + 1)}`;
    case 'reviewer':
      return seat.focus ? `Reviewing (${seat.focus})` : 'Reviewing';
  }
}

// A middle dot with spaces around it, written ASCII-only.
export const DOT = ` ${String.fromCharCode(0xb7)} `;

export const STATE_LABELS: Readonly<Record<TeamState, string>> = {
  splitting: 'Splitting',
  building: 'Building',
  integrating: 'Integrating',
  checking: 'Checking',
  reviewing: 'Reviewing',
  waiting: 'Waiting for an answer',
  held: 'Held',
  blocked: 'Blocked',
  passed: 'Passed',
  stopped: 'Stopped',
};

// A team the person has to act on, or that cannot go on by itself.
export function needsPerson(state: TeamState): boolean {
  return state === 'blocked' || state === 'held';
}

export function isOver(state: TeamState): boolean {
  return state === 'passed' || state === 'stopped';
}

// "Team . building 2/3 . R1/3": parts show while they are built or merged.
export function chipText(card: TeamCard): string {
  const word = STATE_LABELS[card.state].toLowerCase();
  const parts =
    card.partsTotal > 0 && (card.state === 'building' || card.state === 'integrating')
      ? ` ${String(card.partsBuilt)}/${String(card.partsTotal)}`
      : '';
  return ['Team', `${word}${parts}`, `R${String(card.round)}/${String(card.maxRounds)}`].join(DOT);
}

// Texts for the codes of the stop and resume routes.
export const PROBLEM_TEXT = {
  'team-not-found': 'This ticket has no team.',
  'team-not-active': 'The team is over already.',
  'team-not-resumable': 'Only a blocked or held team can be resumed.',
  'team-rounds-used-up': 'The rounds are used up. Start one more round instead.',
  'team-no-round-to-start':
    'No round ended with findings to send back, so there is nothing to fix.',
  'team-resume-refused': 'The team cannot go on. Stop it and plan the ticket again.',
  'team-budget-reached': 'The budget is spent already. Raise it to go on.',
  'team-rounds-max': 'A team has at most 10 rounds.',
  'team-budget-invalid': 'A budget must be more than zero.',
  'team-needs-person': 'Only a person can stop or resume a team.',
  'team-message-empty': 'Write a message first.',
  'team-channel-full': 'The channel is full.',
} as const;

export const CONFLICT_MESSAGE = 'The team changed meanwhile.';
