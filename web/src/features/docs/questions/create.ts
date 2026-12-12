import type { components } from '../../../shared/api/client';
import { trimText } from '../../ticketDrafts/draftModel';
import type { DocTicket } from '../progress/queries';
import type { QuestionDraftItem, QuestionSource } from './queries';

// The limits of a question, in UTF-16 units as the daemon counts them.
export const TITLE_MAX = 400;
export const DESCRIPTION_MAX = 20000;
export const OCCASION_MAX = 400;
export const TICKETS_MAX = 100;

export type CreateQuestionBody = components['schemas']['CreateQuestion'];

// A draft the person works on; the id is its position in the run, so a reload can skip made ones.
export interface QuestionRow {
  id: number;
  title: string;
  description: string;
  // an own answer; a question with one is decided at once
  answer: string;
  source?: QuestionSource;
}

// The drafts not made yet; a long description is cut so that the source line still fits.
export function rowsOf(
  items: readonly QuestionDraftItem[],
  skip: readonly number[],
  path: string,
): QuestionRow[] {
  const done = new Set(skip);
  return items.flatMap((item, id) => {
    if (done.has(id)) return [];
    const row: QuestionRow = {
      id,
      title: item.title,
      description: item.description,
      answer: '',
      ...(item.source == null ? {} : { source: item.source }),
    };
    return [{ ...row, description: cutText(row.description, descriptionRoom(row, path)) }];
  });
}

export function hasTitle(row: QuestionRow): boolean {
  return trimText(row.title) !== '';
}

// 1 or more drafts, each with a title the daemon takes.
export function canCreate(rows: readonly QuestionRow[]): boolean {
  return rows.length >= 1 && rows.every((row) => hasTitle(row) && row.title.length <= TITLE_MAX);
}

export function hasAnswer(row: QuestionRow): boolean {
  return trimText(row.answer) !== '';
}

function oneLine(text: string): string {
  return text.replace(/[\r\n]+/g, ' ').trim();
}

// `Source: <path> > <heading> (lines <a>-<b>)`, without the heading part when there is none.
export function sourceLine(path: string, source: QuestionSource): string {
  const range = `(lines ${String(source.startLine)}-${String(source.endLine)})`;
  const heading = oneLine(source.heading ?? '');
  return heading === '' ? `Source: ${path} ${range}` : `Source: ${path} > ${heading} ${range}`;
}

// The text, a blank line and the source line; a draft without a source keeps its text only.
export function descriptionOf(row: QuestionRow, path: string): string {
  const text = trimText(row.description);
  if (row.source === undefined) return text;
  const line = sourceLine(path, row.source);
  return text === '' ? line : `${text}\n\n${line}`;
}

// How long the text of a draft may be so that the source line still fits the limit.
export function descriptionRoom(row: QuestionRow, path: string): number {
  if (row.source === undefined) return DESCRIPTION_MAX;
  return Math.max(0, DESCRIPTION_MAX - 2 - sourceLine(path, row.source).length);
}

// A cut never splits a surrogate pair.
export function cutText(text: string, max: number): string {
  if (text.length <= max) return text;
  const high = text.charCodeAt(max - 1);
  return text.slice(0, high >= 0xd800 && high <= 0xdbff ? max - 1 : max);
}

export function occasionOf(path: string): string {
  return cutText(`Document ${path}`, OCCASION_MAX);
}

// The tickets of the document that came from the same heading as the question.
export function ticketsFor(row: QuestionRow, tickets: readonly DocTicket[]): string[] {
  const heading = oneLine(row.source?.heading ?? '');
  if (heading === '') return [];
  return tickets
    .filter((ticket) => oneLine(ticket.heading ?? '') === heading)
    .map((ticket) => ticket.key)
    .slice(0, TICKETS_MAX);
}

export function bodyOf(
  row: QuestionRow,
  path: string,
  tickets: readonly DocTicket[],
): CreateQuestionBody {
  const description = descriptionOf(row, path);
  return {
    title: trimText(row.title),
    ...(description === '' ? {} : { description }),
    occasion: occasionOf(path),
    tickets: ticketsFor(row, tickets),
  };
}

// What one draft came to: a question, maybe not answered, or the reason there is none.
export interface CreatedResult {
  kind: 'created';
  row: QuestionRow;
  key: string;
  answered: boolean;
  // why the answer was refused; the question stays open
  answerError: unknown;
}

export interface FailedResult {
  kind: 'failed';
  row: QuestionRow;
  error: unknown;
}

export type RowResult = CreatedResult | FailedResult;

export interface QuestionWrites {
  create: (body: CreateQuestionBody) => Promise<{ key: string; version: number }>;
  answer: (key: string, version: number, text: string) => Promise<unknown>;
  // right after a draft became a question, so a reload does not offer it again
  onCreated?: (row: QuestionRow) => void;
  // a draft another tab made meanwhile is not made twice
  isDone?: (row: QuestionRow) => boolean;
}

// One request per draft, in order; a refused draft or answer does not stop the others.
export async function createInOrder(
  rows: readonly QuestionRow[],
  path: string,
  tickets: readonly DocTicket[],
  writes: QuestionWrites,
): Promise<RowResult[]> {
  const results: RowResult[] = [];
  for (const row of rows) {
    if (writes.isDone?.(row) === true) continue;
    let made: { key: string; version: number };
    try {
      made = await writes.create(bodyOf(row, path, tickets));
    } catch (error) {
      results.push({ kind: 'failed', row, error });
      continue;
    }
    writes.onCreated?.(row);
    let answerError: unknown = null;
    if (hasAnswer(row)) {
      try {
        await writes.answer(made.key, made.version, trimText(row.answer));
      } catch (error) {
        answerError = error;
      }
    }
    results.push({
      kind: 'created',
      row,
      key: made.key,
      answered: hasAnswer(row) && answerError === null,
      answerError,
    });
  }
  return results;
}
