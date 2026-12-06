import type { components } from '../../shared/api/client';
import type { Question } from './queries';

export type OriginKind = components['schemas']['ActorKindDto'];

export const STATE_LABELS = {
  open: 'Open',
  answered: 'Answered',
  discarded: 'Discarded',
} as const;

// What the list filters on besides the state; every criterion set must hold.
export interface QuestionFilter {
  text: string;
  tag: string;
  link: string;
  origin: '' | OriginKind;
  waiting: boolean;
  researched: boolean;
}

export const NO_FILTER: QuestionFilter = {
  text: '',
  tag: '',
  link: '',
  origin: '',
  waiting: false,
  researched: false,
};

export const ORIGINS: readonly (readonly [OriginKind, string])[] = [
  ['human', 'Person'],
  ['session', 'Session'],
  ['subagent', 'Subagent'],
  ['dispatcher', 'Dispatcher'],
];

export function isFiltering(filter: QuestionFilter, withText = true): boolean {
  return (
    (withText && filter.text.trim() !== '') ||
    filter.tag !== '' ||
    filter.link !== '' ||
    filter.origin !== '' ||
    filter.waiting ||
    filter.researched
  );
}

function texts(question: Question): string[] {
  return [
    question.key,
    question.title,
    question.description,
    question.occasion ?? '',
    ...question.tags,
    ...question.tickets.map((ticket) => ticket.key),
  ];
}

// Keeps the order the daemon gave.
export function filterQuestions(
  questions: readonly Question[],
  filter: QuestionFilter,
): Question[] {
  const needle = filter.text.trim().toLowerCase();
  return questions.filter(
    (question) =>
      (filter.tag === '' || question.tags.includes(filter.tag)) &&
      (filter.link === '' || question.tickets.some((ticket) => ticket.key === filter.link)) &&
      (filter.origin === '' || question.originKind === filter.origin) &&
      (!filter.waiting || question.waitingOn.length > 0) &&
      (!filter.researched || question.researched) &&
      (needle === '' || texts(question).some((text) => text.toLowerCase().includes(needle))),
  );
}

export function tagsOf(questions: readonly Question[]): string[] {
  return [...new Set(questions.flatMap((question) => question.tags))].sort();
}

// Tickets the questions are about; the chosen one stays even when no shown question names it.
export function linksOf(questions: readonly Question[], current: string): string[] {
  const keys = new Set(
    questions.flatMap((question) => question.tickets.map((ticket) => ticket.key)),
  );
  if (current !== '') keys.add(current);
  return [...keys].sort();
}
