import {
  FONT_SCALES,
  FONT_SCALE_LABELS,
  useFontScale,
  useSetFontScale,
} from '../../shared/lib/fontScale';
import { Segmented } from '../../shared/ui/Segmented';

// Text size of the whole app, kept with the interface settings of the installation.
export function FontScaleChoice() {
  const scale = useFontScale();
  const setScale = useSetFontScale();
  return (
    <section className="panel page-section settings-card" aria-labelledby="font-scale-heading">
      <h3 id="font-scale-heading">Font size</h3>
      <p className="muted">The size of the text in the whole app.</p>
      <Segmented
        label="Font size"
        value={scale}
        options={FONT_SCALES.map((value) => ({ value, label: FONT_SCALE_LABELS[value] }))}
        onChange={setScale}
      />
    </section>
  );
}
