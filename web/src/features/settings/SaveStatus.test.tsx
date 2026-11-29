import { render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { SaveStatus, type SaveState } from './SaveStatus';
import { SectionContext, type SectionState } from './sectionContext';

function section(slot: HTMLElement | null): SectionState {
  return {
    headingId: undefined,
    sub: undefined,
    slot,
    flagSubs: () => undefined,
    openSub: () => undefined,
  };
}

function slotInBody(): HTMLElement {
  const slot = document.createElement('div');
  document.body.append(slot);
  return slot;
}

function status(state: SaveState, slot: HTMLElement | null) {
  return (
    <SectionContext value={section(slot)}>
      <SaveStatus state={state} />
    </SectionContext>
  );
}

afterEach(() => {
  document.body.replaceChildren();
});

describe('SaveStatus', () => {
  it.each([
    ['idle', 'Nothing to save'],
    ['dirty', 'Not saved yet'],
    ['saving', 'Saving...'],
    ['saved', 'Saved'],
    ['error', 'Not saved'],
  ] as const)('says %s as "%s" in the slot of the page header', (state, text) => {
    const slot = slotInBody();
    render(status(state, slot));
    const line = screen.getByRole('status');
    expect(slot).toContainElement(line);
    expect(line).toHaveTextContent(text);
    expect(line).toHaveClass('save-status', state);
  });

  it('draws a check mark only for a saved section', () => {
    const slot = slotInBody();
    const { rerender } = render(status('saved', slot));
    expect(slot.querySelector('svg')).not.toBeNull();
    rerender(status('dirty', slot));
    expect(slot.querySelector('svg')).toBeNull();
  });

  it('shows nothing without a slot, such as outside of the settings page', () => {
    render(status('dirty', null));
    expect(screen.queryByRole('status')).toBeNull();
  });
});
