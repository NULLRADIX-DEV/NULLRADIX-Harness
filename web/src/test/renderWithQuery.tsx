import { QueryClientProvider } from '@tanstack/react-query';
import { render } from '@testing-library/react';
import type { ReactElement } from 'react';
import { createQueryClient } from '../app/queryClient';
import { fakeApi } from './fakeApi';

// A part rendered alone, with the query client and a daemon answering the interface settings.
export function renderWithQuery(ui: ReactElement) {
  fakeApi();
  const queryClient = createQueryClient({ retry: false });
  return {
    queryClient,
    ...render(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>),
  };
}
