import { localValue } from '../../shared/lib/localSetting';

const OPEN_PREFIX = 'nullradix-docs-open-';

// Blocked or broken storage is no error: the folders then show as by default.
function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

// The folders that differ from the default, which is open, kept per board in this browser.
export function readToggled(boardId: string): Set<string> {
  try {
    const raw = storage()?.getItem(`${OPEN_PREFIX}${boardId}`) ?? null;
    const parsed: unknown = raw === null ? [] : JSON.parse(raw);
    if (!Array.isArray(parsed)) return new Set();
    return new Set(parsed.filter((id): id is string => typeof id === 'string'));
  } catch {
    return new Set();
  }
}

export function saveToggled(boardId: string, toggled: ReadonlySet<string>): void {
  const key = `${OPEN_PREFIX}${boardId}`;
  try {
    if (toggled.size === 0) storage()?.removeItem(key);
    else storage()?.setItem(key, JSON.stringify([...toggled]));
  } catch {
    // the folders stay as they are for this visit
  }
}

export const TREE_MIN = 200;
export const TREE_MAX = 520;
export const TOOLS_MIN = 220;
export const TOOLS_MAX = 520;

export interface DocsWidths {
  // null is the automatic width
  tree: number | null;
  tools: number | null;
}

const NO_WIDTHS: DocsWidths = { tree: null, tools: null };

function width(value: unknown, min: number, max: number): number | null {
  return typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max
    ? value
    : null;
}

// Kept per browser; a value outside the bounds, or junk, is the automatic width.
export const docsWidthsSetting = localValue<DocsWidths>('nullradix-docs-widths', {
  parse: (raw) => {
    if (raw === null) return NO_WIDTHS;
    try {
      const parsed: unknown = JSON.parse(raw);
      if (typeof parsed !== 'object' || parsed === null) return NO_WIDTHS;
      const { tree, tools } = parsed as Record<string, unknown>;
      return { tree: width(tree, TREE_MIN, TREE_MAX), tools: width(tools, TOOLS_MIN, TOOLS_MAX) };
    } catch {
      return NO_WIDTHS;
    }
  },
  serialize: (widths) =>
    widths.tree === null && widths.tools === null ? null : JSON.stringify(widths),
});
