import { useId, type KeyboardEvent } from 'react';
import { Combobox } from '../../shared/ui/Combobox';
import type { Choices } from '../knownValues/queries';
import { useDraft, useInlineDirty } from './useDraft';

function trimmed(text: string): string {
  return text.trim();
}

// Text field saving when it is left or on Enter, and only when the value changed.
export function InlineField({
  label,
  value,
  placeholder,
  busy,
  wide = false,
  readOnly = false,
  hint,
  normalize = trimmed,
  choices,
  separator,
  onSave,
  onConflict,
}: {
  label: string;
  value: string;
  placeholder: string;
  busy: boolean;
  wide?: boolean;
  readOnly?: boolean;
  // Shown on hover, e.g. why the field is read only.
  hint?: string | undefined;
  normalize?: (text: string) => string;
  // Known values offered while typing; a field holding a list also names its separator.
  choices?: Choices | undefined;
  separator?: string;
  onSave: (text: string) => void;
  onConflict: (label: string) => void;
}) {
  const { draft, setDraft, behind, acknowledge } = useDraft(value, normalize);
  const labelId = useId();
  const dirty = !readOnly && normalize(draft) !== normalize(value);
  useInlineDirty(dirty);

  function commit() {
    if (busy || !dirty) return;
    if (behind) {
      acknowledge();
      onConflict(label);
      return;
    }
    onSave(draft);
  }

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    commit();
  }

  return (
    <label className={wide ? 'field wide' : 'field'} data-inline-dirty={dirty ? '' : undefined}>
      <span id={labelId}>{label}</span>
      {choices === undefined ? (
        <input
          value={draft}
          placeholder={placeholder}
          readOnly={readOnly}
          title={hint}
          autoComplete="off"
          onChange={(event) => {
            setDraft(event.target.value);
          }}
          onBlur={commit}
          onKeyDown={onKeyDown}
        />
      ) : (
        <Combobox
          aria-labelledby={labelId}
          value={draft}
          options={choices.options}
          problem={choices.problem}
          {...(separator === undefined ? {} : { separator })}
          placeholder={placeholder}
          readOnly={readOnly}
          title={hint}
          onChange={setDraft}
          onBlur={commit}
          onKeyDown={onKeyDown}
        />
      )}
    </label>
  );
}
