import type { ComponentPropsWithoutRef } from 'react';

type SwitchProps = Omit<
  ComponentPropsWithoutRef<'input'>,
  'type' | 'role' | 'checked' | 'onChange'
> & {
  checked: boolean;
  onChange: (checked: boolean) => void;
};

// An on / off setting: a checkbox that assistive technology reads as a switch.
export function Switch({ onChange, ...rest }: SwitchProps) {
  return (
    <input
      {...rest}
      type="checkbox"
      role="switch"
      onChange={(event) => {
        onChange(event.target.checked);
      }}
    />
  );
}
