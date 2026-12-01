import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { IconButton } from './IconButton';

describe('IconButton', () => {
  it('names the button and its tooltip with the same label and hides the icon', () => {
    render(<IconButton icon="edit" label="Edit project" className="extra" />);
    const button = screen.getByRole('button', { name: 'Edit project' });
    expect(button).toHaveAttribute('title', 'Edit project');
    expect(button).toHaveClass('btn', 'action-icon', 'extra');
    expect(button.querySelector('svg')).toHaveAttribute('aria-hidden', 'true');
    expect(button).toHaveTextContent('');
  });
});
