import { QueryClientProvider } from '@tanstack/react-query';
import { render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { describe, expect, it } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { fakeApi, json } from '../../test/fakeApi';
import { ticket } from '../../test/boardServer';
import { activeSession, dispatchRun } from '../../test/runFixtures';
import { RunningNow } from './RunningNow';

function show(runs: unknown[], sessions: unknown[]) {
  const api = fakeApi({
    'GET /api/v1/runs': () => json(200, { items: runs }),
    'GET /api/v1/sessions': () => json(200, { items: sessions }),
    'GET /api/v1/accounts': () => json(200, { accountsDir: '/a', items: [] }),
  });
  const view = render(
    <QueryClientProvider client={createQueryClient({ retry: false })}>
      <MemoryRouter>
        <RunningNow />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { api, view };
}

describe('RunningNow', () => {
  it('lists active work with a link to the ticket panel, kind and model', async () => {
    show(
      [dispatchRun({ status: 'running', startedAt: Date.now() - 252_000 })],
      [activeSession({ id: 's2', displayState: 'waiting', model: 'claude-opus-5' })],
    );
    expect(await screen.findByRole('region', { name: 'Running now' })).toBeInTheDocument();
    const links = screen.getAllByRole('link');
    expect(links[0]).toHaveAttribute('href', '/board?ticket=ARC-0001');
    expect(screen.getByText('Working')).toBeInTheDocument();
    expect(screen.getByText('Waiting for input')).toBeInTheDocument();
    expect(screen.getByText(/claude-opus-5/)).toBeInTheDocument();
    expect(screen.getByText(/^[34]m \d\ds$/)).toBeInTheDocument();
  });

  it('names a dispatcher run by the title of its ticket', async () => {
    const { api } = show([dispatchRun({ status: 'running', startedAt: Date.now() })], []);
    api.set('GET /api/v1/tickets/ARC-0001', () =>
      json(200, {
        ticket: ticket({ number: 1, title: 'Build the login' }),
        comments: [],
        history: [],
        steps: [],
      }),
    );
    expect(await screen.findByText('Build the login')).toBeInTheDocument();
  });

  it('draws nothing once loaded while no agent runs', async () => {
    const { api, view } = show([dispatchRun()], [activeSession({ displayState: 'idle' })]);
    expect(screen.getByTestId('skeleton-block')).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByTestId('skeleton-block')).not.toBeInTheDocument();
    });
    expect(api.requests('GET /api/v1/runs')).toHaveLength(1);
    expect(view.container).toBeEmptyDOMElement();
  });
});
