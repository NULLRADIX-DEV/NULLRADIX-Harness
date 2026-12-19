import { render, screen } from '@testing-library/react';
import { DOT } from './labels';
import { describe, expect, it } from 'vitest';
import { TeamChip } from './TeamChip';
import type { TeamCard } from './queries';

const card = (over: Partial<TeamCard>): TeamCard => ({
  ticketKey: 'ARC-0001',
  state: 'building',
  round: 1,
  maxRounds: 3,
  partsTotal: 3,
  partsBuilt: 2,
  ...over,
});

describe('TeamChip', () => {
  it('shows a running team calmly', () => {
    render(<TeamChip card={card({})} id="chip" />);
    const chip = screen.getByText(`Team${DOT}building 2/3${DOT}R1/3`);
    expect(chip).not.toHaveClass('card-team-red');
    expect(chip).not.toHaveAttribute('title');
  });

  it('turns red for a blocked or held team and gives the reason as title', () => {
    render(<TeamChip card={card({ state: 'held', holdReason: 'Budget reached' })} id="chip" />);
    const chip = screen.getByTitle('Budget reached');
    expect(chip).toHaveClass('card-team-red');
    expect(chip).toHaveAccessibleName(`Team${DOT}held${DOT}R1/3: Budget reached`);
  });

  it('shows nothing for a stopped team', () => {
    const { container } = render(<TeamChip card={card({ state: 'stopped' })} id="chip" />);
    expect(container).toBeEmptyDOMElement();
  });
});
