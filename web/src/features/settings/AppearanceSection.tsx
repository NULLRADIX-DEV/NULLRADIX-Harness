import { isThemeChoice } from '../../shared/lib/theme';
import { THEME_LABEL } from '../themes/labels';
import { useTheme } from '../../shared/ui/ThemeProvider';
import { ClaudeThemeSection } from '../themes/ClaudeThemeSection';
import { ThemeSettingsPanel } from '../themes/ThemeSettingsPanel';
import { FontScaleChoice } from './FontScaleChoice';
import { ThemeCards } from './ThemeCards';

// plain section, never a slot: the way back must not depend on theme code
function ThemeChoice() {
  const { mode, setMode, installed } = useTheme();
  return (
    <section className="panel page-section settings-card" aria-labelledby="theme-choice-heading">
      <h3 id="theme-choice-heading">{THEME_LABEL.choice}</h3>
      <p className="muted">The look of the whole app. Choose a card to apply it at once.</p>
      <ThemeCards
        mode={mode}
        installed={installed}
        onChoose={(id) => {
          if (isThemeChoice(id)) setMode(id);
        }}
      />
    </section>
  );
}

export function AppearanceSection() {
  return (
    <>
      <ThemeChoice />
      <FontScaleChoice />
      <ThemeSettingsPanel />
      <ClaudeThemeSection />
    </>
  );
}
