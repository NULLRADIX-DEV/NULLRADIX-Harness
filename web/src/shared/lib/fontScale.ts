import { useCallback, useEffect } from 'react';
import {
  FONT_SCALES,
  useInterfaceSettings,
  useUpdateInterface,
  type FontScale,
} from './interfaceSettings';

export { FONT_SCALES };
export type { FontScale };

export const FONT_SCALE_LABELS: Readonly<Record<FontScale, string>> = {
  small: 'Small',
  default: 'Default',
  large: 'Large',
};

export function useFontScale(): FontScale {
  return useInterfaceSettings().fontScale;
}

// Saves the font scale with the other interface settings of the installation.
export function useSetFontScale(): (scale: FontScale) => void {
  const update = useUpdateInterface();
  return useCallback(
    (fontScale) => {
      update({ fontScale });
    },
    [update],
  );
}

// Writes the choice to the root element, where variables.css scales the text sizes.
export function useApplyFontScale(): void {
  const scale = useFontScale();
  useEffect(() => {
    document.documentElement.dataset['fontScale'] = scale;
  }, [scale]);
}
