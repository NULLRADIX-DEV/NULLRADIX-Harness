import { localValue } from '../../shared/lib/localSetting';

export const PANEL_MIN = 480;
export const PANEL_MAX = 2400;

// Kept per viewer in this browser; null follows the automatic width.
export const panelWidthSetting = localValue<number | null>('nullradix-panel-width', {
  parse: (raw) => {
    if (raw === null || !/^\d+$/.test(raw)) return null;
    const width = Number(raw);
    return width >= PANEL_MIN && width <= PANEL_MAX ? width : null;
  },
  serialize: (width) => (width === null ? null : String(width)),
});
