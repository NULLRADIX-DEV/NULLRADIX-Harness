import { useQuery } from '@tanstack/react-query';
import { THEME_LABEL } from './labels';
import { problemMessage } from '../../shared/api/problemMessage';
import { claudeThemeQuery, useSetClaudeTheme, type ClaudeTheme } from '../../shared/query/themes';
import { FormError } from '../../shared/ui/FormError';
import { SettingRow } from '../settings/SettingRow';

const MESSAGES = {};

export function claudeThemeHint(status: ClaudeTheme): string {
  if (!status.enabled) return 'Off: Claude keeps its own look.';
  if (status.state === 'none') return 'The chosen theme brings no Claude theme.';
  const name = status.themeName ?? status.themeId ?? 'The theme';
  if (status.state === 'active') return `Active in Claude: ${name}`;
  return `${name} could not be put into every Claude folder.`;
}

// Only this switch applies theme hooks; plain elements, never slots.
export function ClaudeThemeSection() {
  const status = useQuery(claudeThemeQuery());
  const set = useSetClaudeTheme();
  const data = status.data;
  const warn = data?.state === 'foreign' || data?.state === 'error';
  return (
    <section className="panel page-section settings-card" aria-labelledby="claude-theme-heading">
      <h3 id="claude-theme-heading">{THEME_LABEL.claude}</h3>
      <p className="muted">
        A theme can bring hooks and styles for Claude. They run as code inside Claude, in the
        default Claude folder and in every account folder, and only while this switch is on.
      </p>
      {status.isError && <FormError message="Could not load the Claude theme state." />}
      <SettingRow
        label={THEME_LABEL.claudeSwitch}
        hint={
          data ? (
            <span className={warn ? 'claude-theme-warn' : undefined}>{claudeThemeHint(data)}</span>
          ) : undefined
        }
      >
        {(control) => (
          <input
            {...control}
            type="checkbox"
            role="switch"
            disabled={!data || set.isPending}
            checked={data?.enabled ?? false}
            onChange={(event) => {
              set.mutate(event.target.checked);
            }}
          />
        )}
      </SettingRow>
      {data && data.enabled && data.targets.length > 0 && (
        <ul className="claude-theme-targets" aria-label="Claude folders">
          {data.targets.map((target) => (
            <li key={target.path}>
              <code>{target.path}</code> <span className="muted">{target.state}</span>
              {target.message && <div className="claude-theme-warn">{target.message}</div>}
            </li>
          ))}
        </ul>
      )}
      <FormError message={problemMessage(set.error, MESSAGES, 'Could not change the switch.')} />
    </section>
  );
}
