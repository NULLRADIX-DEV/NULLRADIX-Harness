import { useState } from 'react';

export function foldKey(area: string): string {
  return `nullradix.memory.folded.${area}`;
}

// Fold ids of a section and of a kind group in it; a group id is only unique per section.
export function sectionFoldId(sectionId: string): string {
  return `section:${sectionId}`;
}

export function groupFoldId(sectionId: string, groupId: string): string {
  return `group:${sectionId}:${groupId}`;
}

function readFolded(area: string): ReadonlySet<string> {
  try {
    const raw = window.localStorage.getItem(foldKey(area));
    if (raw === null) return new Set();
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return new Set();
    return new Set(parsed.filter((item): item is string => typeof item === 'string'));
  } catch {
    return new Set();
  }
}

function saveFolded(area: string, folded: ReadonlySet<string>) {
  try {
    window.localStorage.setItem(foldKey(area), JSON.stringify([...folded]));
  } catch {
    // nothing to keep it in
  }
}

// Folded groups of one area (project key or `general`), kept in this browser.
export function useFoldedGroups(area: string): {
  folded: (groupId: string) => boolean;
  toggle: (groupId: string) => void;
} {
  const [state, setState] = useState(() => ({ area, folded: readFolded(area) }));
  let current = state;
  if (state.area !== area) {
    current = { area, folded: readFolded(area) };
    setState(current);
  }
  function toggle(groupId: string) {
    // the write is idempotent, so a repeated call of the updater is harmless
    setState((before) => {
      const next = new Set(before.folded);
      if (!next.delete(groupId)) next.add(groupId);
      saveFolded(before.area, next);
      return { area: before.area, folded: next };
    });
  }
  return { folded: (groupId) => current.folded.has(groupId), toggle };
}
