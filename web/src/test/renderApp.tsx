import { render } from '@testing-library/react';
import { RouterProvider, createBrowserRouter, createMemoryRouter } from 'react-router';
import { AppProviders } from '../app/providers';
import { createQueryClient } from '../app/queryClient';
import { routes } from '../app/routes';

// The app at `path`; the browser history is for tests reading the address of the window.
export function renderApp(path = '/', options: { history?: 'memory' | 'browser' } = {}) {
  const queryClient = createQueryClient({ retry: false });
  let router;
  if (options.history === 'browser') {
    window.history.replaceState({}, '', path);
    router = createBrowserRouter(routes);
  } else {
    router = createMemoryRouter(routes, { initialEntries: [path] });
  }
  const view = render(
    <AppProviders queryClient={queryClient}>
      <RouterProvider router={router} />
    </AppProviders>,
  );
  return { ...view, router, queryClient };
}
