import { render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { describe, expect, it } from 'vitest';
import { FormError } from './FormError';

describe('FormError', () => {
  it('shows nothing without a message', () => {
    const { container } = render(
      <MemoryRouter>
        <FormError message={null} fix={{ label: 'Open accounts', to: '/settings#accounts' }} />
      </MemoryRouter>,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it('shows the message alone without a fix', () => {
    render(<FormError message="Failed" />);
    expect(screen.getByRole('alert')).toHaveTextContent('Failed');
    expect(screen.queryByRole('link')).toBeNull();
  });

  it('shows the button to the fix next to the message', () => {
    render(
      <MemoryRouter>
        <FormError
          message="No account"
          fix={{ label: 'Open accounts', to: '/settings#accounts' }}
        />
      </MemoryRouter>,
    );
    expect(screen.getByRole('alert')).toHaveTextContent('No account');
    expect(screen.getByRole('link', { name: 'Open accounts' })).toHaveAttribute(
      'href',
      '/settings#accounts',
    );
  });
});
