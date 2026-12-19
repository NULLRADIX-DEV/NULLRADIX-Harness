import { formatTokens } from '../runs/format';
import {
  BUILDERS_MAX,
  CENTS_MAX,
  NAME_MAX,
  PROMPT_MAX,
  RESERVED_NAME,
  REVIEWERS_MAX,
  TOKENS_MAX,
} from './labels';
import type {
  CreateTeamTemplate,
  Scope,
  TeamTemplate,
  TemplateSeat,
  UpdateTeamTemplate,
} from './queries';

export type Focus = 'correctness' | 'security' | 'custom';

export const FOCUS_LABEL: Readonly<Record<Focus, string>> = {
  correctness: 'Correctness',
  security: 'Security',
  custom: 'Custom',
};

export interface SeatDraft {
  // identity of the seat in the form, kept while seats are added and removed
  key: number;
  // empty follows the profile choice of the ticket
  profile: string;
  focus: Focus;
  prompt: string;
}

export interface Draft {
  name: string;
  isDefault: boolean;
  maxRounds: string;
  budgetCents: string;
  budgetTokens: string;
  orchestrator: SeatDraft;
  builders: SeatDraft[];
  reviewers: SeatDraft[];
}

let lastKey = 0;

function seat(profile = '', focus: Focus = 'correctness', prompt = ''): SeatDraft {
  lastKey += 1;
  return { key: lastKey, profile, focus, prompt };
}

export function newBuilder(): SeatDraft {
  return seat();
}

export function newReviewer(taken: readonly SeatDraft[]): SeatDraft {
  const used = new Set(taken.map((each) => each.focus));
  const focus = (['correctness', 'security', 'custom'] as const).find((f) => !used.has(f));
  return seat('', focus ?? 'correctness');
}

function seatOf(source: TemplateSeat): SeatDraft {
  return seat(source.profile ?? '', source.focus ?? 'correctness', source.prompt ?? '');
}

function seatsOfRole(template: TeamTemplate, role: TemplateSeat['role']): SeatDraft[] {
  return template.members
    .filter((member) => member.role === role)
    .sort((a, b) => a.slot - b.slot)
    .map(seatOf);
}

// The form of a template; none gives a new one shaped like the built-in default.
export function draftOf(template: TeamTemplate | null): Draft {
  if (template === null) {
    return {
      name: '',
      isDefault: false,
      maxRounds: '3',
      budgetCents: '',
      budgetTokens: '',
      orchestrator: seat(),
      builders: [seat(), seat()],
      reviewers: [seat('', 'correctness'), seat('', 'security')],
    };
  }
  return {
    name: template.name,
    isDefault: template.isDefault,
    maxRounds: String(template.maxRounds),
    budgetCents: template.budgetCents == null ? '' : String(template.budgetCents),
    budgetTokens: template.budgetTokens == null ? '' : String(template.budgetTokens),
    orchestrator: seatsOfRole(template, 'orchestrator')[0] ?? seat(),
    builders: seatsOfRole(template, 'builder'),
    reviewers: seatsOfRole(template, 'reviewer'),
  };
}

// The seats in the order the daemon is sent them; its field problems count in this order.
export function orderedSeats(draft: Draft): SeatDraft[] {
  return [draft.orchestrator, ...draft.builders, ...draft.reviewers];
}

function text(value: string): string | undefined {
  const trimmed = value.trim();
  return trimmed === '' ? undefined : trimmed;
}

// The profile and prompt of a seat; a blank one is left out.
function choices(each: SeatDraft): { profile?: string; prompt?: string } {
  const profile = text(each.profile);
  const prompt = text(each.prompt);
  return {
    ...(profile === undefined ? {} : { profile }),
    ...(prompt === undefined ? {} : { prompt }),
  };
}

export function seatsOf(draft: Draft): TemplateSeat[] {
  const orchestrator: TemplateSeat = {
    role: 'orchestrator',
    slot: 0,
    profileGone: false,
    ...choices(draft.orchestrator),
  };
  const builders = draft.builders.map((each, slot): TemplateSeat => ({
    role: 'builder',
    slot,
    profileGone: false,
    ...choices(each),
  }));
  const reviewers = draft.reviewers.map((each, slot): TemplateSeat => ({
    role: 'reviewer',
    slot,
    focus: each.focus,
    profileGone: false,
    ...choices(each),
  }));
  return [orchestrator, ...builders, ...reviewers];
}

export type Limit =
  { kind: 'none' } | { kind: 'value'; value: number } | { kind: 'bad'; message: string };

// What a limit field asks for; empty means no limit.
export function limitOf(input: string, max: number): Limit {
  const trimmed = input.trim();
  if (trimmed === '') return { kind: 'none' };
  const value = Number(trimmed);
  if (!/^\d+$/.test(trimmed) || !Number.isSafeInteger(value) || value < 1 || value > max) {
    return {
      kind: 'bad',
      message: `Use a whole number from 1 to ${String(max)}, or leave it empty.`,
    };
  }
  return { kind: 'value', value };
}

export interface SeatProblems {
  profile?: string;
  prompt?: string;
}

export interface Problems {
  name?: string;
  budgetCents?: string;
  budgetTokens?: string;
  // by the key of the seat
  seats: ReadonlyMap<number, SeatProblems>;
  count: number;
}

const NAME_PATTERN = /^[a-z0-9-]+$/;

export const NAME_PROBLEM = `Use 1 to ${String(NAME_MAX)} characters from a-z, 0-9 and -.`;

// What is wrong with the form, by the rules of the daemon; `profiles` is none while unknown.
export function check(
  draft: Draft,
  taken: readonly string[],
  profiles: readonly string[] | undefined,
): Problems {
  const found: { name?: string; budgetCents?: string; budgetTokens?: string } = {};
  const name = draft.name.trim();
  if (name !== '') {
    if (name.length > NAME_MAX || !NAME_PATTERN.test(name)) found.name = NAME_PROBLEM;
    else if (name === RESERVED_NAME)
      found.name = `${RESERVED_NAME} is taken by the label team:single.`;
    else if (taken.includes(name)) found.name = 'This scope already has a template with this name.';
  }
  const cents = limitOf(draft.budgetCents, CENTS_MAX);
  if (cents.kind === 'bad') found.budgetCents = cents.message;
  const tokens = limitOf(draft.budgetTokens, TOKENS_MAX);
  if (tokens.kind === 'bad') found.budgetTokens = tokens.message;

  const seats = new Map<number, SeatProblems>();
  const reviewerKeys = new Set(draft.reviewers.map((each) => each.key));
  for (const each of orderedSeats(draft)) {
    const problems: SeatProblems = {};
    const profile = each.profile.trim();
    if (profile !== '' && profiles !== undefined && !profiles.includes(profile)) {
      problems.profile = `No profile is named ${profile}. Pick another.`;
    }
    if (each.prompt.length > PROMPT_MAX) {
      problems.prompt = `Use at most ${String(PROMPT_MAX)} characters.`;
    } else if (reviewerKeys.has(each.key) && each.focus === 'custom' && each.prompt.trim() === '') {
      problems.prompt = 'A custom reviewer needs a prompt.';
    }
    if (problems.profile !== undefined || problems.prompt !== undefined) {
      seats.set(each.key, problems);
    }
  }
  return {
    ...found,
    seats,
    count: Object.keys(found).length + seats.size,
  };
}

// The comparable form of a draft, without the keys of its seats.
export function fingerprint(draft: Draft): string {
  return JSON.stringify([
    draft.name.trim(),
    draft.isDefault,
    draft.maxRounds,
    draft.budgetCents.trim(),
    draft.budgetTokens.trim(),
    seatsOf(draft),
  ]);
}

function limit(input: string, max: number): number | null {
  const typed = limitOf(input, max);
  return typed.kind === 'value' ? typed.value : null;
}

export function createOf(draft: Draft, scope: Scope): CreateTeamTemplate {
  return {
    ...(scope === null ? {} : { projectId: scope }),
    name: draft.name.trim(),
    isDefault: draft.isDefault,
    maxRounds: Number(draft.maxRounds),
    budgetCents: limit(draft.budgetCents, CENTS_MAX),
    budgetTokens: limit(draft.budgetTokens, TOKENS_MAX),
    members: seatsOf(draft),
  };
}

// Only what the person changed against `base`; the version is the one the save is based on.
export function patchOf(base: TeamTemplate, draft: Draft, version: number): UpdateTeamTemplate {
  const was = draftOf(base);
  const patch: UpdateTeamTemplate = { version };
  if (draft.name.trim() !== was.name) patch.name = draft.name.trim();
  if (draft.isDefault !== was.isDefault) patch.isDefault = draft.isDefault;
  if (draft.maxRounds !== was.maxRounds) patch.maxRounds = Number(draft.maxRounds);
  if (draft.budgetCents.trim() !== was.budgetCents) {
    patch.budgetCents = limit(draft.budgetCents, CENTS_MAX);
  }
  if (draft.budgetTokens.trim() !== was.budgetTokens) {
    patch.budgetTokens = limit(draft.budgetTokens, TOKENS_MAX);
  }
  const seats = seatsOf(draft);
  if (JSON.stringify(seats) !== JSON.stringify(seatsOf(was))) patch.members = seats;
  return patch;
}

export function seatLabel(role: 'Builder' | 'Reviewer', index: number): string {
  return `${role} ${String(index + 1)}`;
}

export function canAddBuilder(draft: Draft): boolean {
  return draft.builders.length < BUILDERS_MAX;
}

export function canAddReviewer(draft: Draft): boolean {
  return draft.reviewers.length < REVIEWERS_MAX;
}

function plural(count: number, one: string): string {
  return `${String(count)} ${one}${count === 1 ? '' : 's'}`;
}

export function roundsText(template: TeamTemplate): string {
  return plural(template.maxRounds, 'round');
}

export function budgetText(template: TeamTemplate): string {
  const parts: string[] = [];
  if (template.budgetCents != null) parts.push(`$${(template.budgetCents / 100).toFixed(2)}`);
  if (template.budgetTokens != null) parts.push(`${formatTokens(template.budgetTokens)} tokens`);
  return parts.length === 0 ? 'No budget' : `Budget ${parts.join(', ')}`;
}

// Who is on the team, such as `2 builders, reviewers correctness and security`.
export function membersText(template: TeamTemplate): string {
  const reviewers = template.members
    .filter((member) => member.role === 'reviewer')
    .sort((a, b) => a.slot - b.slot);
  const builders = template.members.filter((member) => member.role === 'builder').length;
  const review =
    reviewers.length === 0
      ? 'no reviewers'
      : `reviewers ${reviewers.map((member) => member.focus ?? 'custom').join(' and ')}`;
  return `${plural(builders, 'builder')}, ${review}`;
}
