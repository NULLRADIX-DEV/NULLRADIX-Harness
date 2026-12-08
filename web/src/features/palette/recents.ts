import { NAV_ITEMS } from '../../app/layout/navigation';
import { TICKET_PARAM } from '../board/BoardPage';
import { OTHER_PAGES, type PaletteEntry } from './entries';

export const RECENT_STORAGE_KEY = 'nullradix-palette-recent';
export const RECENT_LIMIT = 6;

export type Recent =
  { kind: 'ticket'; key: string; title: string } | { kind: 'page'; path: string; label: string };

function isRecent(value: unknown): value is Recent {
  if (typeof value !== 'object' || value === null) return false;
  const item = value as Partial<Record<'kind' | 'key' | 'title' | 'path' | 'label', unknown>>;
  if (item.kind === 'ticket') return typeof item.key === 'string' && typeof item.title === 'string';
  return item.kind === 'page' && typeof item.path === 'string' && typeof item.label === 'string';
}

function idOf(recent: Recent): string {
  return recent.kind === 'ticket' ? `ticket:${recent.key}` : `page:${recent.path}`;
}

// Newest first; storage that fails or holds something else gives an empty list.
export function loadRecents(): Recent[] {
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(RECENT_STORAGE_KEY) ?? '[]');
    return Array.isArray(parsed) ? parsed.filter(isRecent).slice(0, RECENT_LIMIT) : [];
  } catch {
    return [];
  }
}

// The item moves to the front; the list lasts only for this visit where storage fails.
export function recordRecent(recent: Recent): void {
  const next = [recent, ...loadRecents().filter((item) => idOf(item) !== idOf(recent))];
  try {
    window.localStorage.setItem(RECENT_STORAGE_KEY, JSON.stringify(next.slice(0, RECENT_LIMIT)));
  } catch {
    // nothing to keep it in
  }
}

export function recentEntries(recents: readonly Recent[]): PaletteEntry[] {
  return recents.map((recent): PaletteEntry => {
    if (recent.kind === 'page') {
      return {
        id: `recent:${idOf(recent)}`,
        group: 'recent',
        label: recent.label,
        detail: 'Page',
        text: recent.label.toLowerCase(),
        target: { kind: 'go', to: recent.path },
      };
    }
    return {
      id: `recent:${idOf(recent)}`,
      group: 'recent',
      label: recent.title,
      key: recent.key,
      detail: 'Ticket',
      text: `${recent.key} ${recent.title}`.toLowerCase(),
      ticketKey: recent.key,
      target: { kind: 'go', to: `/board?${TICKET_PARAM}=${encodeURIComponent(recent.key)}` },
    };
  });
}

export function pageRecent(pathname: string): Recent | null {
  const item = [...NAV_ITEMS, ...OTHER_PAGES].find((page) => page.path === pathname);
  return item ? { kind: 'page', path: item.path, label: item.label } : null;
}
