import { useEffect } from 'react';
import { localSetting } from './localSetting';

export const FONT_SCALES = ['small', 'default', 'large'] as const;
export type FontScale = (typeof FONT_SCALES)[number];

export const FONT_SCALE_LABELS: Readonly<Record<FontScale, string>> = {
  small: 'Small',
  default: 'Default',
  large: 'Large',
};

export const fontScaleSetting = localSetting<FontScale>(
  'nullradix-font-scale',
  FONT_SCALES,
  'default',
);

// Writes the choice to the root element, where variables.css scales the text sizes.
export function useApplyFontScale(): void {
  const scale = fontScaleSetting.use();
  useEffect(() => {
    document.documentElement.dataset['fontScale'] = scale;
  }, [scale]);
}
