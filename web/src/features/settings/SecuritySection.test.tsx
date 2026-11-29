import { screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';

const ROUTE = '/api/v1/settings/step-up';
const LABEL = 'Ask for a confirmation before changing commands';

describe('SecuritySection', () => {
  it('shows the confirmation switch outside the dispatcher form', async () => {
    fakeApi({ [`GET ${ROUTE}`]: () => json(200, { required: true }) });
    renderApp('/settings#security');
    const toggle = await screen.findByRole('checkbox', { name: LABEL });
    expect(toggle).toBeChecked();
    expect(screen.queryByRole('form', { name: 'Dispatcher configuration' })).toBeNull();
  });

  it('turns the check back on and sends the choice', async () => {
    const api = fakeApi({
      [`GET ${ROUTE}`]: () => json(200, { required: false }),
      [`PUT ${ROUTE}`]: () => json(200, { required: true }),
    });
    renderApp('/settings#security');
    const toggle = await screen.findByRole('checkbox', { name: LABEL });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    await userEvent.click(toggle);
    await waitFor(() => {
      expect(api.requests(`PUT ${ROUTE}`)).toHaveLength(1);
    });
    expect(await api.requests(`PUT ${ROUTE}`)[0]?.clone().json()).toEqual({ required: true });
  });

  it('asks for a code before the check goes off', async () => {
    fakeApi({ [`GET ${ROUTE}`]: () => json(200, { required: true }) });
    renderApp('/settings#security');
    await userEvent.click(await screen.findByRole('checkbox', { name: LABEL }));
    expect(await screen.findByRole('textbox', { name: 'Confirmation code' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Turn off' })).toBeInTheDocument();
  });
});
