import type { RowControlProps } from '../settings/SettingRow';

interface DraftInputProps {
  control: RowControlProps;
  value: string;
  disabled: boolean;
  placeholder?: string;
  inputMode?: 'text' | 'url' | 'numeric';
  onChange: (value: string) => void;
  // called when the field is left or Enter is pressed
  onCommit: () => void;
}

// A text field that saves when it is left or Enter is pressed, never on each key.
export function DraftInput({
  control,
  value,
  disabled,
  placeholder,
  inputMode = 'text',
  onChange,
  onCommit,
}: DraftInputProps) {
  return (
    <input
      {...control}
      type="text"
      inputMode={inputMode}
      autoComplete="off"
      autoCapitalize="off"
      spellCheck={false}
      placeholder={placeholder}
      disabled={disabled}
      value={value}
      onChange={(event) => {
        onChange(event.target.value);
      }}
      onBlur={onCommit}
      onKeyDown={(event) => {
        if (event.key === 'Enter') onCommit();
      }}
    />
  );
}
