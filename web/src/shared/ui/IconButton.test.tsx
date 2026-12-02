import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { IconButton } from './IconButton';

describe('IconButton', () => {
  it('names the button with the label, hides the icon and has no native title', () => {
    render(<IconButton icon="edit" label="Edit project" className="extra" />);
    const button = screen.getByRole('button', { name: 'Edit project' });
    expect(button).not.toHaveAttribute('title');
    expect(button).toHaveClass('btn', 'action-icon', 'extra');
    expect(button.querySelector('svg')).toHaveAttribute('aria-hidden', 'true');
    expect(button).toHaveTextContent('');
  });

  it('shows the label and shortcut as a tooltip on keyboard focus', async () => {
    const user = userEvent.setup();
    render(<IconButton icon="edit" label="Edit project" shortcut="E" />);
    await user.tab();
    expect(screen.getByRole('tooltip')).toHaveTextContent('Edit project');
    expect(screen.getByRole('tooltip').querySelector('kbd')).toHaveTextContent('E');
  });
});
