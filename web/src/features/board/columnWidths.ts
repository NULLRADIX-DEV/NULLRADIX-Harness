import { localValue } from '../../shared/lib/localSetting';
import { COLUMNS } from '../tickets/labels';
import type { Column } from '../tickets/queries';

export const COLUMN_MIN = 180;
export const COLUMN_MAX = 640;

export type ColumnWidths = Readonly<Partial<Record<Column, number>>>;

const FLEXIBLE = `minmax(${String(COLUMN_MIN)}px, 1fr)`;

function isWidth(value: unknown): value is number {
  return Number.isInteger(value) && Number(value) >= COLUMN_MIN && Number(value) <= COLUMN_MAX;
}

// Per viewer and browser, the same on every board; a column without an entry is flexible.
export const columnWidthsSetting = localValue<ColumnWidths>('nullradix-column-widths', {
  parse: (raw) => {
    if (raw === null) return {};
    let parsed: unknown;
    try {
      parsed = JSON.parse(raw);
    } catch {
      return {};
    }
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return {};
    const stored = parsed as Record<string, unknown>;
    const widths: Partial<Record<Column, number>> = {};
    for (const column of COLUMNS) {
      const width = stored[column];
      if (isWidth(width)) widths[column] = width;
    }
    return widths;
  },
  serialize: (widths) => (Object.keys(widths).length === 0 ? null : JSON.stringify(widths)),
});

// The grid tracks of the columns shown, in their order.
export function columnTemplate(widths: ColumnWidths, shown: readonly Column[] = COLUMNS): string {
  return shown
    .map((column) => {
      const width = widths[column];
      return width === undefined ? FLEXIBLE : `${String(width)}px`;
    })
    .join(' ');
}

// The widths with one column set, or back to flexible when px is null.
export function withWidth(widths: ColumnWidths, column: Column, px: number | null): ColumnWidths {
  const next: Partial<Record<Column, number>> = {};
  for (const known of COLUMNS) {
    const width = known === column ? px : widths[known];
    if (width !== undefined && width !== null) next[known] = width;
  }
  return next;
}
