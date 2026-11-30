import type { ReactNode } from 'react';
import { Button } from '../../shared/ui/Button';
import { Combobox } from '../../shared/ui/Combobox';
import type { Choices } from '../knownValues/queries';
import { SettingRow, labelIdOf } from '../settings/SettingRow';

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
    // Known values offered while typing.
    choices?: Choices;
    // Off for keys, where an unknown entry names nothing new.
    marksNew?: boolean;
  },
) {
  const classes = [props.short === true ? 'short' : '', props.mono === true ? 'mono' : ''];
  const { choices } = props;
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error}>
      {(control) =>
        choices === undefined ? (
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
        ) : (
          <Combobox
            {...control}
            aria-labelledby={labelIdOf(control.id)}
            className={classes.join(' ').trim()}
            value={props.value}
            options={choices.options}
            hints={choices.hints}
            problem={choices.problem}
            marksNew={props.marksNew ?? true}
            {...(props.placeholder === undefined ? {} : { placeholder: props.placeholder })}
            onChange={props.onChange}
          />
        )
      }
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
  props: Common & {
    value: string;
    onChange: (value: string) => void;
    rows?: number;
    // Known values for a list with one entry per line.
    choices?: Choices;
  },
) {
  const { choices } = props;
  const rows = props.rows ?? 4;
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error} wide>
      {(control) =>
        choices === undefined ? (
          <textarea
            {...control}
            rows={rows}
            value={props.value}
            spellCheck={false}
            onChange={(event) => {
              props.onChange(event.target.value);
            }}
          />
        ) : (
          <Combobox
            {...control}
            aria-labelledby={labelIdOf(control.id)}
            rows={rows}
            separator={'\n'}
            value={props.value}
            options={choices.options}
            problem={choices.problem}
            onChange={props.onChange}
          />
        )
      }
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
    <details className="account-picker" role="group" aria-label={label}>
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
