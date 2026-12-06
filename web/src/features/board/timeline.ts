import { STATUS_LABELS } from '../runs/format';
import { isActive, type Run } from '../runs/queries';
import type { Comment, HistoryLine } from '../tickets/queries';
import { NO_BRANCH_REASON, type BranchCommit, type BranchCommits } from './commitQueries';
import { historyView, type HistoryView, type Tone } from './history';

export type TimelineKind =
  'status' | 'claim' | 'run' | 'question' | 'git' | 'comment' | 'content' | 'other';

// The order of the filter chips.
export const TIMELINE_KINDS: readonly TimelineKind[] = [
  'status',
  'claim',
  'run',
  'question',
  'git',
  'comment',
  'content',
  'other',
];

export const KIND_LABELS: Readonly<Record<TimelineKind, string>> = {
  status: 'Status',
  claim: 'Claim',
  run: 'Runs',
  question: 'Questions',
  git: 'Git',
  comment: 'Comments',
  content: 'Content',
  other: 'Other',
};

export interface TimelineView extends HistoryView {
  // A comment text, shown as Markdown.
  markdown?: string;
}

export interface TimelineEvent {
  // Unique among the events of one ticket and stable while more are added.
  key: string;
  at: number;
  kind: TimelineKind;
  view: TimelineView;
}

export function fieldKind(field: string): TimelineKind {
  switch (field) {
    case 'status':
    case 'blockedReason':
      return 'status';
    case 'assignee':
    case 'planningClaimBy':
      return 'claim';
    case 'question':
      return 'question';
    case 'branch':
    case 'worktree':
    case 'targetBranch':
      return 'git';
    case 'title':
    case 'description':
    case 'plan':
    case 'handbook':
    case 'diagram':
    case 'acceptance':
    case 'step':
      return 'content';
    default:
      return 'other';
  }
}

type Marker = NonNullable<Comment['systemMarker']>;

interface MarkerLook {
  title: string;
  tone: Tone;
  // The text is the reason of a failure and shows in the error box.
  failure?: true;
  // The text is a note on the title and stands out less.
  quiet?: true;
}

const MARKERS: Readonly<Record<Marker, MarkerLook>> = {
  start: { title: 'Run started', tone: 'info' },
  abort: { title: 'Run aborted', tone: 'error', failure: true },
  pause: { title: 'Dispatcher paused', tone: 'warn' },
  question: { title: 'Waiting on a question', tone: 'warn' },
  setup: { title: 'Worktree setup failed', tone: 'error', failure: true },
  review: { title: 'Waiting for review before the merge', tone: 'warn' },
  'review-returned': { title: 'Returned to the agent', tone: 'info' },
  'research-empty': { title: 'Research found nothing', tone: 'plain' },
  'plan-empty': { title: 'Plan came back empty', tone: 'plain' },
  merged: { title: 'Merged', tone: 'ok' },
  'merge-conflict': { title: 'Merge conflict', tone: 'error', failure: true },
  'merge-wait': { title: 'Merge waits', tone: 'warn', quiet: true },
  merge: { title: 'Merge', tone: 'plain', quiet: true },
};

const GIT_MARKERS: ReadonlySet<string> = new Set([
  'merged',
  'merge-conflict',
  'merge-wait',
  'merge',
]);

function markerLook(marker: string | null | undefined): MarkerLook | undefined {
  if (marker === null || marker === undefined || !Object.hasOwn(MARKERS, marker)) return undefined;
  return (MARKERS as Readonly<Record<string, MarkerLook>>)[marker];
}

// A marker this client does not know counts as a plain comment.
export function markerKind(marker: string | null | undefined): TimelineKind {
  if (marker === null || marker === undefined) return 'comment';
  if (GIT_MARKERS.has(marker)) return 'git';
  return markerLook(marker) === undefined ? 'comment' : 'run';
}

function commentView(comment: Comment): TimelineView {
  const look = markerLook(comment.systemMarker);
  if (look === undefined) {
    const human = comment.authorKind === 'human';
    return {
      tone: human ? 'info' : 'plain',
      title: comment.authorName,
      meta: [human ? 'person' : 'agent'],
      highlight: true,
      markdown: comment.body,
    };
  }
  const body = comment.body.trim();
  return {
    tone: look.tone,
    title: look.title,
    meta: [comment.authorName],
    highlight: look.quiet !== true,
    ...(body === ''
      ? {}
      : look.failure === true
        ? { error: comment.body }
        : { detail: comment.body }),
  };
}

function runEvents(run: Run): TimelineEvent[] {
  const events: TimelineEvent[] = [];
  if (run.startedAt !== null && run.startedAt !== undefined) {
    events.push({
      key: `r-${run.id}-start`,
      at: run.startedAt,
      kind: 'run',
      view: { tone: 'info', title: `${run.label} started`, meta: [], highlight: false },
    });
  }
  if (run.finishedAt !== null && run.finishedAt !== undefined && !isActive(run.status)) {
    const meta =
      run.exitCode === null || run.exitCode === undefined ? [] : [`exit ${String(run.exitCode)}`];
    const done = run.status === 'succeeded';
    events.push({
      key: `r-${run.id}-end`,
      at: run.finishedAt,
      kind: 'run',
      view: {
        tone: done ? 'ok' : 'error',
        title: done
          ? `${run.label} finished`
          : `${run.label} ${STATUS_LABELS[run.status].toLowerCase()}`,
        meta,
        highlight: true,
        ...(!done && run.error ? { error: run.error } : {}),
      },
    });
  }
  return events;
}

const COMMIT_ID_LENGTH = 9;

function commitEvent(commit: BranchCommit): TimelineEvent {
  return {
    key: `g-${commit.hash}`,
    at: commit.at,
    kind: 'git',
    view: {
      tone: 'plain',
      title: commit.subject,
      meta: [`Commit ${commit.hash.slice(0, COMMIT_ID_LENGTH)}`, commit.author],
      highlight: false,
    },
  };
}

// One list, oldest first; equal times keep the order history, comments, runs, commits.
export function buildTimeline(
  history: readonly HistoryLine[],
  comments: readonly Comment[],
  runs: readonly Run[],
  commits: readonly BranchCommit[] = [],
): TimelineEvent[] {
  const events: TimelineEvent[] = [
    ...history.map((line, index): TimelineEvent => ({
      key: `h-${String(index)}`,
      at: line.at,
      kind: fieldKind(line.field),
      view: historyView(line),
    })),
    ...comments.map((comment): TimelineEvent => ({
      key: `c-${comment.id}`,
      at: comment.createdAt,
      kind: markerKind(comment.systemMarker),
      view: commentView(comment),
    })),
    ...runs.flatMap(runEvents),
    ...commits.map(commitEvent),
  ];
  return events.sort((a, b) => a.at - b.at);
}

// The note under the bar when commits could not be read; a ticket that never had a branch has none.
export function commitsNote(
  commits: BranchCommits | undefined,
  requestFailed: boolean,
): string | undefined {
  if (requestFailed) return 'Commits cannot be read: the request failed';
  if (commits === undefined || commits.status === 'ok') return undefined;
  if (commits.status === 'unavailable' && commits.reason === NO_BRANCH_REASON) return undefined;
  return `Commits cannot be read: ${commits.reason ?? 'no reason was given'}`;
}

export function countKinds(events: readonly TimelineEvent[]): ReadonlyMap<TimelineKind, number> {
  const counts = new Map<TimelineKind, number>();
  for (const event of events) counts.set(event.kind, (counts.get(event.kind) ?? 0) + 1);
  return counts;
}

const FOLD_CHARACTERS = 600;
const FOLD_LINES = 8;

// Long texts start folded.
export function isLongText(text: string): boolean {
  return text.length > FOLD_CHARACTERS || text.split('\n').length > FOLD_LINES;
}

const DAY = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'long' });
const DAY_WITH_YEAR = new Intl.DateTimeFormat(undefined, {
  day: 'numeric',
  month: 'long',
  year: 'numeric',
});

function startOfDay(at: number): number {
  const date = new Date(at);
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

// Today, Yesterday or the date, with the year when it is not the current one.
export function dayLabel(at: number, now: number): string {
  const days = Math.round((startOfDay(now) - startOfDay(at)) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  const sameYear = new Date(at).getFullYear() === new Date(now).getFullYear();
  return (sameYear ? DAY : DAY_WITH_YEAR).format(at);
}

export interface Day<Item> {
  label: string;
  items: Item[];
}

// Neighbours of the same day under one label, in the order given.
export function byDay<Item extends { at: number }>(
  items: readonly Item[],
  now: number,
): Day<Item>[] {
  const days: Day<Item>[] = [];
  for (const item of items) {
    const label = dayLabel(item.at, now);
    const last = days.at(-1);
    if (last?.label === label) last.items.push(item);
    else days.push({ label, items: [item] });
  }
  return days;
}
