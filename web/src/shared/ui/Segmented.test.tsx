import { render, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { Segmented } from './Segmented';

const OPTIONS = [
  { value: 'a', label: 'Alpha' },
  { value: 'b', label: 'Beta' },
];

describe('Segmented', () => {
  it('blocks every choice while disabled', async () => {
    const onChange = vi.fn();
    render(<Segmented label="Pick" value="a" options={OPTIONS} onChange={onChange} disabled />);
    expect(screen.getByRole('radio', { name: 'Beta' })).toBeDisabled();
    await userEvent.click(screen.getByRole('radio', { name: 'Beta' }));
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole('radiogroup', { name: 'Pick' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
  });

  it('takes the id, the description and the invalid mark of its setting row', () => {
    render(
      <>
        <span id="name">Named elsewhere</span>
        <Segmented
          label="Pick"
          value="a"
          options={OPTIONS}
          onChange={() => undefined}
          id="control"
          aria-labelledby="name"
          aria-describedby="hint"
          aria-invalid
        />
      </>,
    );
    const group = screen.getByRole('radiogroup', { name: 'Named elsewhere' });
    expect(group).toHaveAttribute('id', 'control');
    expect(group).toHaveAttribute('aria-describedby', 'hint');
    expect(group).toHaveAttribute('aria-invalid', 'true');
    expect(group).not.toHaveAttribute('aria-label');
  });
});
