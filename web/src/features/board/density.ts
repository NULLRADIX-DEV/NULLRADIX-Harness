import { useCallback } from 'react';
import {
  DENSITIES,
  useInterfaceSettings,
  useUpdateInterface,
  type Density,
} from '../../shared/lib/interfaceSettings';

export { DENSITIES };
export type { Density };

export const DENSITY_LABELS: Readonly<Record<Density, string>> = {
  comfortable: 'Comfortable',
  compact: 'Compact',
};

export function useDensity(): Density {
  return useInterfaceSettings().density;
}

// Saves the density with the other interface settings of the installation.
export function useSetDensity(): (density: Density) => void {
  const update = useUpdateInterface();
  return useCallback(
    (density) => {
      update({ density });
    },
    [update],
  );
}
