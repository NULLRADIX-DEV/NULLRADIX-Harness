import { THEME_LABELS, THEME_MODES, isThemeChoice } from '../../shared/lib/theme';
import { useTheme } from '../../shared/ui/ThemeProvider';
import { ClaudeThemeSection } from '../themes/ClaudeThemeSection';
import { ThemeSettingsPanel } from '../themes/ThemeSettingsPanel';
import { SettingRow } from './SettingRow';

// plain section, never a slot: the way back must not depend on theme code
function ThemeChoice() {
  const { mode, setMode, installed } = useTheme();
  return (
    <section className="panel page-section" aria-labelledby="theme-choice-heading">
      <h3 id="theme-choice-heading" className="visually-hidden">
        Theme
      </h3>
      <SettingRow label="Theme" hint="The look of the whole app. Installed themes are listed too.">
        {(control) => (
          <select
            {...control}
            value={mode}
            onChange={(event) => {
              if (isThemeChoice(event.target.value)) setMode(event.target.value);
            }}
          >
            {THEME_MODES.map((theme) => (
              <option key={theme} value={theme}>
                {THEME_LABELS[theme]}
              </option>
            ))}
            {installed.map((theme) => (
              <option key={theme.id} value={theme.id}>
                {theme.name}
              </option>
            ))}
          </select>
        )}
      </SettingRow>
    </section>
  );
}

export function AppearanceSection() {
  return (
    <>
      <ThemeChoice />
      <ThemeSettingsPanel />
      <ClaudeThemeSection />
    </>
  );
}
