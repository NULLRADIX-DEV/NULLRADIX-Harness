import type { ProblemMessages } from '../../shared/api/problemMessage';
import type { LogStop, SearchField } from './queries';

export const SEARCH_MESSAGES: ProblemMessages = {
  'search-query-empty': 'Type a word to search for.',
  'search-query-invalid':
    'These words cannot be searched. Use at most 20 words, of which at most 4 are shorter than three characters, and no control characters.',
};

export const FIELD_LABELS: Readonly<Record<SearchField, string>> = {
  title: 'Title',
  description: 'Description',
  acceptance: 'Acceptance',
  plan: 'Plan',
  handbook: 'Handbook',
  'decision-text': 'Decision',
  'decision-reason': 'Reason',
  body: 'Text',
  comment: 'Comment',
  label: 'Label',
  error: 'Error',
  'abort-reason': 'Abort reason',
};

// What ended a log search; the daemon's limits are 50 hits, 64 MiB and 3 seconds.
export const STOP_TEXTS: Readonly<Record<LogStop, string>> = {
  hits: 'Stopped at the hit limit.',
  bytes: 'Stopped after reading 64 MiB of output.',
  time: 'Stopped after 3 seconds.',
  done: 'Looked through the output of every run.',
};
