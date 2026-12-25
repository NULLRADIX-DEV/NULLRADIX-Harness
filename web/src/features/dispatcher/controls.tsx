import { useState } from 'react';
import { Button } from '../../shared/ui/Button';
import { Combobox } from '../../shared/ui/Combobox';
import { Select, type SelectItem } from '../../shared/ui/Select';
import type { Choices } from '../knownValues/queries';
import { SettingRow, labelIdOf } from '../settings/SettingRow';

interface Common {
  label: string;
  hint?: string | undefined;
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
    options: readonly SelectItem[];
  },
) {
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error}>
      {(control) => (
        <Select
          {...control}
          value={props.value}
          options={props.options}
          onChange={props.onChange}
        />
      )}
    </SettingRow>
  );
}

function lines(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line !== '');
}

// A field adding one line to a list, picked from known values or typed and taken on Enter.
function LineAdder({
  label,
  value,
  choices,
  onChange,
}: {
  label: string;
  value: string;
  choices: Choices;
  onChange: (value: string) => void;
}) {
  const [entry, setEntry] = useState('');
  const present = new Set(lines(value));
  const add = (line: string) => {
    const added = line.trim();
    if (added === '') return;
    onChange([...lines(value), added].join('\n'));
    setEntry('');
  };
  return (
    <Combobox
      aria-label={label}
      className="mono"
      value={entry}
      options={choices.options?.filter((option) => !present.has(option))}
      problem={choices.problem}
      marksNew={false}
      onChange={setEntry}
      onChoose={add}
      onKeyDown={(event) => {
        if (event.key !== 'Enter') return;
        event.preventDefault();
        add(entry);
      }}
    />
  );
}

export function AreaSetting(
  props: Common & {
    value: string;
    onChange: (value: string) => void;
    rows?: number;
    // Known values for a list with one entry per line, added through a field of their own.
    adder?: { label: string; choices: Choices };
  },
) {
  const { adder } = props;
  return (
    <SettingRow label={props.label} hint={props.hint} error={props.error} wide>
      {(control) => (
        <>
          <textarea
            {...control}
            rows={props.rows ?? 4}
            value={props.value}
            spellCheck={false}
            onChange={(event) => {
              props.onChange(event.target.value);
            }}
          />
          {adder !== undefined && (
            <LineAdder
              label={adder.label}
              value={props.value}
              choices={adder.choices}
              onChange={props.onChange}
            />
          )}
        </>
      )}
    </SettingRow>
  );
}

export interface AccountChoice {
  slug: string;
  name: string;
  enabled: boolean;
  kind: 'claude' | 'codex' | 'openrouter';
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
      .map((slug) => ({ slug, name: slug, enabled: false, kind: 'claude' as const })),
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
