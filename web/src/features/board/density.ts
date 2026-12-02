import { localSetting } from '../../shared/lib/localSetting';

export const DENSITIES = ['comfortable', 'compact'] as const;
export type Density = (typeof DENSITIES)[number];

export const DENSITY_LABELS: Readonly<Record<Density, string>> = {
  comfortable: 'Comfortable',
  compact: 'Compact',
};

// Kept per viewer in this browser until user settings live on the server.
export const densitySetting = localSetting<Density>('nullradix-density', DENSITIES, 'comfortable');

export function toggleDensity() {
  densitySetting.set(densitySetting.get() === 'compact' ? 'comfortable' : 'compact');
}

export function useDensity(): Density {
  return densitySetting.use();
}
