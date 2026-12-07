import {
  DENSITIES,
  FONT_SCALES,
  type FoldedColumn,
  type InterfacePatch,
} from '../shared/lib/interfaceSettings';

// Where the settings lived in this browser before the daemon kept them.
export const DENSITY_KEY = 'nullradix-density';
export const FONT_SCALE_KEY = 'nullradix-font-scale';
export const FOLDED_PREFIX = 'nullradix-folded-';

const COLUMNS: readonly FoldedColumn[] = [
  'backlog',
  'waiting',
  'in-planning',
  'planned',
  'in-progress',
  'blocked',
  'done',
  'not-needed',
];

export interface LocalValues {
  // the old choices that are still valid; none when only junk was left
  patch: InterfacePatch;
  // every key the move owns that holds something, valid or not
  keys: string[];
}

function read(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function foldedKeys(): string[] {
  const keys: string[] = [];
  try {
    for (let at = 0; at < window.localStorage.length; at += 1) {
      const key = window.localStorage.key(at);
      if (key?.startsWith(FOLDED_PREFIX)) keys.push(key);
    }
  } catch {
    // no storage, nothing to move
  }
  return keys;
}

function columnsOf(raw: string): FoldedColumn[] | undefined {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return undefined;
    const found = (parsed as unknown[]).filter((item): item is FoldedColumn =>
      COLUMNS.some((column) => column === item),
    );
    return [...new Set(found)];
  } catch {
    return undefined;
  }
}

// The old browser values; folded columns only of boards that exist, as the daemon knows them.
export function readLocalValues(boards: ReadonlySet<string>): LocalValues {
  const patch: InterfacePatch = {};
  const keys: string[] = [];
  const density = read(DENSITY_KEY);
  if (density !== null) keys.push(DENSITY_KEY);
  const known = DENSITIES.find((value) => value === density);
  if (known) patch.density = known;
  const scale = read(FONT_SCALE_KEY);
  if (scale !== null) keys.push(FONT_SCALE_KEY);
  const knownScale = FONT_SCALES.find((value) => value === scale);
  if (knownScale) patch.fontScale = knownScale;
  const folded: Record<string, FoldedColumn[]> = {};
  for (const key of foldedKeys()) {
    keys.push(key);
    const raw = read(key);
    const board = key.slice(FOLDED_PREFIX.length);
    const columns = raw === null ? undefined : columnsOf(raw);
    if (columns && boards.has(board)) folded[board] = columns;
  }
  if (Object.keys(folded).length > 0) patch.foldedColumns = folded;
  return { patch, keys };
}

export function forgetLocalValues(keys: readonly string[]): void {
  try {
    for (const key of keys) window.localStorage.removeItem(key);
  } catch {
    // nothing to remove it from
  }
}

// Whether the browser still holds old values, so boards are only asked for when needed.
export function holdsFoldedColumns(): boolean {
  return foldedKeys().length > 0;
}
