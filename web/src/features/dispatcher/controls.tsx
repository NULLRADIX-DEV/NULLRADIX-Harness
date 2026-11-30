import type { ReactNode } from 'react';
import { Button } from '../../shared/ui/Button';
import { SettingRow } from '../settings/SettingRow';

interface Common {
  label: string;
  hint?: string;
  error?: string | undefined;
}

export function TextSetting(
  props: Common & {
    value: string;
    onChange: (value: string) => void;
    placeholder?: string;
    short?: boolean;
    mono?: boolean;
  },
) {
  const classes = [props.short === true ? 'short' : '', props.mono === true ? 'mono' : ''];
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error}>
      {(control) => (
        <input
          {...control}
          className={classes.join(' ').trim()}
          value={props.value}
          placeholder={props.placeholder}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            props.onChange(event.target.value);
          }}
        />
      )}
    </SettingRow>
  );
}

export function NumberSetting(
  props: Common & { value: string; onChange: (value: string) => void },
) {
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error}>
      {(control) => (
        <input
          {...control}
          className="short"
          inputMode="numeric"
          value={props.value}
          autoComplete="off"
          onChange={(event) => {
            props.onChange(event.target.value);
          }}
        />
      )}
    </SettingRow>
  );
}

// A checkbox styled as a switch; its role is still the checkbox role.
export function CheckSetting(
  props: Common & { checked: boolean; onChange: (checked: boolean) => void; disabled?: boolean },
) {
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error}>
      {(control) => (
        <input
          {...control}
          type="checkbox"
          checked={props.checked}
          disabled={props.disabled}
          onChange={(event) => {
            props.onChange(event.target.checked);
          }}
        />
      )}
    </SettingRow>
  );
}

export function SelectSetting(
  props: Common & {
    value: string;
    onChange: (value: string) => void;
    children: ReactNode;
  },
) {
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error}>
      {(control) => (
        <select
          {...control}
          value={props.value}
          onChange={(event) => {
            props.onChange(event.target.value);
          }}
        >
          {props.children}
        </select>
      )}
    </SettingRow>
  );
}

export function AreaSetting(
  props: Common & { value: string; onChange: (value: string) => void; rows?: number },
) {
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error} wide>
      {(control) => (
        <textarea
          {...control}
          rows={props.rows ?? 4}
          value={props.value}
          spellCheck={false}
          onChange={(event) => {
            props.onChange(event.target.value);
          }}
        />
      )}
    </SettingRow>
  );
}

export interface AccountChoice {
  slug: string;
  name: string;
  enabled: boolean;
}

// Several accounts in the order they were ticked; ids no account has any more stay visible.
export function AccountPicker({
  label,
  value,
  accounts,
  emptyText,
  error,
  onChange,
}: {
  label: string;
  value: readonly string[];
  accounts: readonly AccountChoice[];
  emptyText: string;
  error?: string | undefined;
  onChange: (value: string[]) => void;
}) {
  const known = new Set(accounts.map((account) => account.slug));
  const choices: AccountChoice[] = [
    ...accounts,
    ...value
      .filter((slug) => !known.has(slug))
      .map((slug) => ({ slug, name: slug, enabled: false })),
  ];
  const name = (slug: string) => choices.find((choice) => choice.slug === slug)?.name ?? slug;
  const toggle = (slug: string) => {
    onChange(value.includes(slug) ? value.filter((item) => item !== slug) : [...value, slug]);
  };
  return (
    <details
      className="account-picker"
      role="group"
      aria-label={label}
      onKeyDown={(event) => {
        const picker = event.currentTarget;
        if (event.key !== 'Escape' || !picker.open) return;
        // an open list closes on its own Escape; the dialog around it stays
        event.stopPropagation();
        picker.open = false;
        picker.querySelector('summary')?.focus();
      }}
    >
      <summary>{value.length === 0 ? emptyText : value.map(name).join(', ')}</summary>
      <div className="account-picker-menu">
        {choices.map((choice) => (
          <label key={choice.slug}>
            <input
              type="checkbox"
              checked={value.includes(choice.slug)}
              aria-label={`${label}: ${choice.name}`}
              onChange={() => {
                toggle(choice.slug);
              }}
            />
            <span>{choice.name}</span>
            {!known.has(choice.slug) ? (
              <small>unknown</small>
            ) : (
              !choice.enabled && <small>off</small>
            )}
          </label>
        ))}
        {value.length > 0 && (
          <Button
            type="button"
            onClick={() => {
              onChange([]);
            }}
          >
            Clear ({emptyText})
          </Button>
        )}
      </div>
      {error !== undefined && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </details>
  );
}
