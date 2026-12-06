import { useId, type KeyboardEvent } from 'react';
import { Combobox } from '../../shared/ui/Combobox';
import type { Choices } from '../knownValues/queries';
import type { TicketChange } from '../tickets/queries';
import type { TicketActions } from './useTicketActions';
import { writes } from './conflict';
import { useDraft, useInlineDirty, useResolved } from './useDraft';

function trimmed(text: string): string {
  return text.trim();
}

// Text field saving when it is left or on Enter, and only when the value changed.
export function InlineField({
  label,
  value,
  placeholder,
  actions,
  wide = false,
  readOnly = false,
  hint,
  normalize = trimmed,
  choices,
  separator,
  change,
}: {
  label: string;
  value: string;
  placeholder: string;
  actions: TicketActions;
  wide?: boolean;
  readOnly?: boolean;
  // Shown on hover, e.g. why the field is read only.
  hint?: string | undefined;
  normalize?: (text: string) => string;
  // Known values offered while typing; a field holding a list also names its separator.
  choices?: Choices | undefined;
  separator?: string;
  // The change that saves `text` as the value of this field.
  change: (text: string) => TicketChange;
}) {
  const { draft, setDraft, behind, reset, keep } = useDraft(value, normalize);
  const labelId = useId();
  const dirty = !readOnly && normalize(draft) !== normalize(value);
  useInlineDirty(dirty);
  useResolved(actions.resolved, Object.keys(change(value)), (outcome, kept) => {
    if (outcome === 'reloaded') reset();
    else keep((text) => writes(change(text), kept));
  });

  function commit() {
    if (!dirty) return;
    if (behind) actions.conflict(change(draft));
    else void actions.save(change(draft));
  }

  function onBlur() {
    if (!actions.busy) commit();
  }

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    if (!actions.saving) commit();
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
          onBlur={onBlur}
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
          onBlur={onBlur}
          onKeyDown={onKeyDown}
        />
      )}
    </label>
  );
}
