import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { SettingRow } from './SettingRow';

describe('SettingRow', () => {
  it('names the control by the label and describes it with the hint', () => {
    render(
      <SettingRow label="Window" hint="Local time.">
        {(control) => <input {...control} />}
      </SettingRow>,
    );
    const input = screen.getByRole('textbox', { name: 'Window' });
    expect(input).toHaveAccessibleDescription('Local time.');
    expect(input).not.toHaveAttribute('aria-invalid');
  });

  it('adds the problem to the description and marks the control invalid', () => {
    render(
      <SettingRow label="Window" hint="Local time." error="Fill in both times.">
        {(control) => <input {...control} />}
      </SettingRow>,
    );
    const input = screen.getByRole('textbox', { name: 'Window' });
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input).toHaveAccessibleDescription('Local time. Fill in both times.');
    expect(screen.getByRole('alert')).toHaveTextContent('Fill in both times.');
  });

  it('describes nothing without a hint and a problem', () => {
    render(<SettingRow label="Window">{(control) => <input {...control} />}</SettingRow>);
    expect(screen.getByRole('textbox')).not.toHaveAttribute('aria-describedby');
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('puts a wide control under the text', () => {
    const { container } = render(
      <SettingRow label="Allowed" wide>
        {(control) => <textarea {...control} />}
      </SettingRow>,
    );
    expect(container.querySelector('.setting-row')).toHaveClass('wide');
  });

  it('gives every row its own ids', () => {
    render(
      <>
        <SettingRow label="One" hint="a">
          {(control) => <input {...control} />}
        </SettingRow>
        <SettingRow label="Two" hint="b">
          {(control) => <input {...control} />}
        </SettingRow>
      </>,
    );
    expect(screen.getByRole('textbox', { name: 'One' })).toHaveAccessibleDescription('a');
    expect(screen.getByRole('textbox', { name: 'Two' })).toHaveAccessibleDescription('b');
  });
});
