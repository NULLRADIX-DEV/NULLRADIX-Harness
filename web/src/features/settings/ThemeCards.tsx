import { useId, type CSSProperties } from 'react';
import { THEME_LABEL } from '../themes/labels';
import { THEME_LABELS, THEME_MODES, isThemeMode, type ThemeMode } from '../../shared/lib/theme';
import type { Theme } from '../../shared/query/themes';

interface Palette {
  bg: string;
  side: string;
  card: string;
  line: string;
  accent: string;
  text: string;
}

// Values of variables.css; an installed theme without an image builds on its scheme.
const LIGHT: Palette = {
  bg: '#f7f7f8',
  side: '#fbfbfc',
  card: '#ffffff',
  line: '#e8e8ec',
  accent: '#4f46e5',
  text: '#111114',
};
const DARK: Palette = {
  bg: '#0c0c0e',
  side: '#111114',
  card: '#161619',
  line: '#26262b',
  accent: '#8b8cf8',
  text: '#ededf0',
};
const NULLRADIX: Palette = {
  bg: '#08080a',
  side: '#0b0b0d',
  card: '#121215',
  line: '#222227',
  accent: '#e4e4e7',
  text: '#f4f4f5',
};

type Scheme = 'light' | 'dark' | 'system';

const SCHEME_LABEL: Record<Scheme, string> = {
  light: 'Light',
  dark: 'Dark',
  system: 'Follows system',
};

const BUILT_IN: Record<ThemeMode, { meta: string; scheme: Scheme; palette: Palette }> = {
  nullradix: { meta: 'NULLRADIX, dark and monochrome', scheme: 'dark', palette: NULLRADIX },
  system: { meta: 'NULLRADIX, follows the system', scheme: 'system', palette: LIGHT },
  light: { meta: 'NULLRADIX, always light', scheme: 'light', palette: LIGHT },
  dark: { meta: 'NULLRADIX, always dark', scheme: 'dark', palette: DARK },
};

interface Card {
  id: string;
  name: string;
  meta: string;
  builtIn: boolean;
  scheme: Scheme;
  claude: boolean;
  code: boolean;
  image: string | null;
  palette: Palette;
}

function cardsOf(installed: readonly Theme[]): Card[] {
  const built: Card[] = THEME_MODES.map((id) => ({
    id,
    name: THEME_LABELS[id],
    ...BUILT_IN[id],
    builtIn: true,
    claude: false,
    code: false,
    image: null,
  }));
  const own: Card[] = installed
    .filter((theme) => !isThemeMode(theme.id))
    .map((theme) => {
      const base = theme.colorScheme === 'dark' ? DARK : LIGHT;
      const start = theme.startColor ?? null;
      return {
        id: theme.id,
        name: theme.name,
        meta: `${theme.author} - v${theme.packageVersion}`,
        builtIn: false,
        scheme: theme.colorScheme === 'dark' ? 'dark' : 'light',
        claude: theme.claudeTheme,
        code: theme.hasCode,
        image: theme.previewUrl ?? null,
        palette: start ? { ...base, bg: start, side: start } : base,
      };
    });
  return [...built, ...own];
}

function MiniUi({ palette, split }: { palette: Palette; split?: boolean }) {
  const vars = {
    '--p-bg': palette.bg,
    '--p-side': palette.side,
    '--p-card': palette.card,
    '--p-line': palette.line,
    '--p-accent': palette.accent,
    '--p-text': palette.text,
  } as CSSProperties;
  return (
    <div className={split ? 'mini-ui split' : 'mini-ui'} style={vars}>
      <div className="mini-side">
        <i style={{ width: '70%', opacity: 0.55 }} />
        <i className="accent" style={{ width: '88%' }} />
        <i style={{ width: '60%', opacity: 0.3 }} />
        <i style={{ width: '76%', opacity: 0.3 }} />
      </div>
      <div className="mini-main">
        <i className="title" />
        <div className="mini-card">
          <i style={{ width: '80%' }} />
          <i style={{ width: '60%' }} />
          <b />
        </div>
      </div>
    </div>
  );
}

// The package image or a small interface in the theme colors; System splits light and dark.
function Preview({ card }: { card: Card }) {
  if (card.image)
    return <img className="theme-preview" src={card.image} alt={`Preview of ${card.name}`} />;
  return (
    <div className="theme-preview" aria-hidden="true">
      <MiniUi palette={card.scheme === 'system' ? LIGHT : card.palette} />
      {card.scheme === 'system' && <MiniUi palette={DARK} split />}
    </div>
  );
}

// Plain markup, never a slot: the way back to a built-in theme must not depend on theme code.
export function ThemeCards({
  mode,
  installed,
  onChoose,
}: {
  mode: string;
  installed: readonly Theme[];
  onChoose: (id: string) => void;
}) {
  const group = useId();
  return (
    <div className="theme-grid" role="radiogroup" aria-label={THEME_LABEL.choice}>
      {cardsOf(installed).map((card) => {
        const active = card.id === mode;
        const nameId = `${group}-${card.id}-name`;
        const metaId = `${group}-${card.id}-meta`;
        return (
          <label key={card.id} className={active ? 'theme-card active' : 'theme-card'}>
            <input
              type="radio"
              name={group}
              className="theme-select"
              checked={active}
              aria-labelledby={nameId}
              aria-describedby={metaId}
              onChange={() => {
                onChoose(card.id);
              }}
            />
            <Preview card={card} />
            <span className="theme-card-title">
              <span className="theme-card-name">
                <strong id={nameId}>{card.name}</strong>
                {active && <span className="theme-badge current">current</span>}
              </span>
              <span className="theme-card-meta" id={metaId}>
                {card.meta}
              </span>
            </span>
            <span className="theme-card-chips">
              {card.builtIn ? (
                <span className="theme-chip official">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" aria-hidden="true">
                    <path d="M12 3l8 3v6c0 4.5-3.4 8.3-8 9-4.6-.7-8-4.5-8-9V6l8-3z" />
                    <path d="M9 12l2 2 4-4" />
                  </svg>
                  Built in
                </span>
              ) : (
                <span className="theme-chip">Installed</span>
              )}
              <span className="theme-chip">{SCHEME_LABEL[card.scheme]}</span>
              {card.claude && (
                <span className="theme-chip claude" title="Brings a theme for Claude">
                  Claude
                </span>
              )}
              {card.code && (
                <span
                  className="theme-chip with-code"
                  title="Replaces parts of the interface with code"
                >
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" aria-hidden="true">
                    <path d="M8 7l-5 5 5 5" />
                    <path d="M16 7l5 5-5 5" />
                  </svg>
                  With code
                </span>
              )}
            </span>
          </label>
        );
      })}
    </div>
  );
}
