import { splitList } from '../tickets/labels';
import type {
  CreateMemoryInput,
  Memory,
  MemoryKind,
  MemoryScope,
  UpdateMemoryInput,
} from './queries';

// The fields of the form, as the person types them.
export interface MemoryDraft {
  title: string;
  body: string;
  kind: MemoryKind;
  description: string;
  why: string;
  howToApply: string;
  tags: string;
  always: boolean;
  scope: MemoryScope;
  projectId: string;
  boardId: string;
  // local date and time as a datetime-local field writes it
  validFrom: string;
  validUntil: string;
}

export const EMPTY_DRAFT: MemoryDraft = {
  title: '',
  body: '',
  description: '',
  why: '',
  howToApply: '',
  kind: 'knowledge',
  tags: '',
  always: false,
  scope: 'global',
  projectId: '',
  boardId: '',
  validFrom: '',
  validUntil: '',
};

function pad(value: number): string {
  return String(value).padStart(2, '0');
}

export function toLocalInput(millis: number | null | undefined): string {
  if (millis == null) return '';
  const date = new Date(millis);
  const day = `${String(date.getFullYear())}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  return `${day}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function fromLocalInput(text: string): number | null {
  if (text === '') return null;
  const millis = new Date(text).getTime();
  return Number.isNaN(millis) ? null : millis;
}

export function draftOf(memory: Memory): MemoryDraft {
  return {
    title: memory.title,
    body: memory.body,
    description: memory.description ?? '',
    why: memory.why ?? '',
    howToApply: memory.howToApply ?? '',
    kind: memory.kind,
    tags: memory.tags.join(', '),
    always: memory.always,
    scope: memory.scope,
    projectId: memory.projectId ?? '',
    boardId: memory.boardId ?? '',
    validFrom: toLocalInput(memory.validFrom),
    validUntil: toLocalInput(memory.validUntil),
  };
}

function scopeFields(draft: MemoryDraft) {
  if (draft.scope === 'project') return { scope: 'project' as const, project: draft.projectId };
  if (draft.scope === 'board') return { scope: 'board' as const, board: draft.boardId };
  return { scope: 'global' as const };
}

export function createInput(draft: MemoryDraft): CreateMemoryInput {
  const from = fromLocalInput(draft.validFrom);
  const until = fromLocalInput(draft.validUntil);
  return {
    kind: draft.kind,
    title: draft.title.trim(),
    body: draft.body,
    tags: splitList(draft.tags),
    always: draft.always,
    ...scopeFields(draft),
    ...(draft.description.trim() === '' ? {} : { description: draft.description.trim() }),
    ...(draft.why.trim() === '' ? {} : { why: draft.why }),
    ...(draft.howToApply.trim() === '' ? {} : { howToApply: draft.howToApply }),
    ...(from === null ? {} : { validFrom: from }),
    ...(until === null ? {} : { validUntil: until }),
  };
}

// Only what changed since the form opened; the rest stays as another tab may have saved it.
export function patchOf(opened: MemoryDraft, now: MemoryDraft): UpdateMemoryInput {
  const scopeChanged =
    now.scope !== opened.scope ||
    (now.scope === 'project' && now.projectId !== opened.projectId) ||
    (now.scope === 'board' && now.boardId !== opened.boardId);
  const validityChanged =
    now.validFrom !== opened.validFrom || now.validUntil !== opened.validUntil;
  return {
    ...(now.title.trim() === opened.title.trim() ? {} : { title: now.title.trim() }),
    ...(now.body === opened.body ? {} : { body: now.body }),
    ...(now.kind === opened.kind ? {} : { kind: now.kind }),
    ...(now.tags === opened.tags ? {} : { tags: splitList(now.tags) }),
    ...(now.always === opened.always ? {} : { always: now.always }),
    // a blank text clears the field on the daemon
    ...(now.description.trim() === opened.description.trim()
      ? {}
      : { description: now.description.trim() }),
    ...(now.why === opened.why ? {} : { why: now.why }),
    ...(now.howToApply === opened.howToApply ? {} : { howToApply: now.howToApply }),
    ...(scopeChanged ? scopeFields(now) : {}),
    ...(validityChanged
      ? {
          validity: {
            from: fromLocalInput(now.validFrom),
            until: fromLocalInput(now.validUntil),
          },
        }
      : {}),
  };
}
