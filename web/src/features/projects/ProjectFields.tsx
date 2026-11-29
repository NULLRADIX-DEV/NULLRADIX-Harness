import { KEY_MAX_LENGTH, NAME_MAX_LENGTH } from './limits';

export const KEY_HINT =
  '2 to 6 characters, a letter first, then letters or digits. Ticket keys start with it.';

// The key of a new project; it is always typed in capitals.
export function ProjectKeyField({
  label,
  value,
  onChange,
  hintId,
  className = '',
  autoFocus = false,
}: {
  label: string;
  value: string;
  onChange: (key: string) => void;
  hintId: string;
  className?: string;
  autoFocus?: boolean;
}) {
  return (
    <label className={`field ${className}`}>
      <span>{label}</span>
      <input
        className="mono"
        value={value}
        maxLength={KEY_MAX_LENGTH}
        autoComplete="off"
        spellCheck={false}
        autoFocus={autoFocus}
        aria-describedby={hintId}
        onChange={(event) => {
          onChange(event.target.value.toUpperCase());
        }}
      />
    </label>
  );
}

export function ProjectKeyHint({ id }: { id: string }) {
  return (
    <p id={id} className="field-hint muted">
      {KEY_HINT}
    </p>
  );
}

export function ProjectNameField({
  label,
  value,
  onChange,
  className = '',
}: {
  label: string;
  value: string;
  onChange: (name: string) => void;
  className?: string;
}) {
  return (
    <label className={`field ${className}`}>
      <span>{label}</span>
      <input
        value={value}
        maxLength={NAME_MAX_LENGTH}
        autoComplete="off"
        onChange={(event) => {
          onChange(event.target.value);
        }}
      />
    </label>
  );
}
