import { useId, type CSSProperties } from 'react';
import { Badge } from '../../shared/ui/Badge';
import { THEME_LABEL } from '../themes/labels';
import { THEME_LABELS, THEME_MODES, isThemeMode, type ThemeMode } from '../../shared/lib/theme';
import type { Theme } from '../../shared/query/themes';

// The look of a mini interface: the colors come from variables.css through these attributes.
interface Look {
  theme: 'light' | 'dark';
  mode?: 'nullradix';
  // background of an installed theme without an image
  start?: string;
}

type Scheme = 'light' | 'dark' | 'system';

const SCHEME_LABEL: Record<Scheme, string> = {
  light: 'Light',
  dark: 'Dark',
  system: 'Follows system',
};

const BUILT_IN: Record<ThemeMode, { meta: string; scheme: Scheme; look: Look }> = {
  nullradix: {
    meta: 'NULLRADIX, dark and monochrome',
    scheme: 'dark',
    look: { theme: 'dark', mode: 'nullradix' },
  },
  system: { meta: 'NULLRADIX, follows the system', scheme: 'system', look: { theme: 'light' } },
  light: { meta: 'NULLRADIX, always light', scheme: 'light', look: { theme: 'light' } },
  dark: { meta: 'NULLRADIX, always dark', scheme: 'dark', look: { theme: 'dark' } },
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
  look: Look;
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
    .map((theme) => ({
      id: theme.id,
      name: theme.name,
      meta: `${theme.author} - v${theme.packageVersion}`,
      builtIn: false,
      scheme: theme.colorScheme === 'dark' ? 'dark' : 'light',
      claude: theme.claudeTheme,
      code: theme.hasCode,
      image: theme.previewUrl ?? null,
      look: {
        theme: theme.colorScheme === 'dark' ? 'dark' : 'light',
        ...(theme.startColor ? { start: theme.startColor } : {}),
      },
    }));
  return [...built, ...own];
}

function MiniUi({ look, split }: { look: Look; split?: boolean }) {
  const start = look.start
    ? ({ '--bg': look.start, '--sidebar-bg': look.start } as CSSProperties)
    : undefined;
  return (
    <div
      className={split ? 'mini-ui split' : 'mini-ui'}
      data-preview-theme={look.theme}
      data-preview-mode={look.mode}
      style={start}
    >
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
      <MiniUi look={card.look} />
      {card.scheme === 'system' && <MiniUi look={{ theme: 'dark' }} split />}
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
                <Badge tone="accent" className="theme-chip">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" aria-hidden="true">
                    <path d="M12 3l8 3v6c0 4.5-3.4 8.3-8 9-4.6-.7-8-4.5-8-9V6l8-3z" />
                    <path d="M9 12l2 2 4-4" />
                  </svg>
                  Built in
                </Badge>
              ) : (
                <Badge className="theme-chip">Installed</Badge>
              )}
              <Badge className="theme-chip">{SCHEME_LABEL[card.scheme]}</Badge>
              {card.claude && (
                <Badge tone="accent" className="theme-chip" title="Brings a theme for Claude">
                  Claude
                </Badge>
              )}
              {card.code && (
                <Badge
                  tone="waiting"
                  className="theme-chip"
                  title="Replaces parts of the interface with code"
                >
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" aria-hidden="true">
                    <path d="M8 7l-5 5 5 5" />
                    <path d="M16 7l5 5-5 5" />
                  </svg>
                  With code
                </Badge>
              )}
            </span>
          </label>
        );
      })}
    </div>
  );
}
