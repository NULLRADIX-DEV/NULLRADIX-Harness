import { render, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { POPOVER_CLASS, inPopover } from './popover';

describe('inPopover', () => {
  it('tells events from inside a popover from events anywhere else', async () => {
    render(
      <>
        <div className={POPOVER_CLASS}>
          <button type="button">Inside</button>
        </div>
        <button type="button">Outside</button>
      </>,
    );
    const seen: boolean[] = [];
    const listen = (event: Event) => {
      seen.push(inPopover(event));
    };
    document.addEventListener('pointerdown', listen, true);
    await userEvent.click(screen.getByRole('button', { name: 'Inside' }));
    await userEvent.click(screen.getByRole('button', { name: 'Outside' }));
    document.removeEventListener('pointerdown', listen, true);
    expect(seen).toEqual([true, false]);
  });
});
