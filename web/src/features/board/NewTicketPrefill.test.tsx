import { render, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { AppProviders } from '../../app/providers';
import { createQueryClient } from '../../app/queryClient';
import { BOARD_ID, PROJECT_ID, board, boardServer, entry, ticket } from '../../test/boardServer';
import type { TicketStatus } from '../tickets/queries';
import { NewTicketDialog } from './NewTicketDialog';

const CREATE = `POST /api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/tickets`;

async function create(status: TicketStatus) {
  const { api } = boardServer({ entries: [entry(ticket())] });
  render(
    <AppProviders queryClient={createQueryClient({ retry: false })}>
      <NewTicketDialog
        board={board()}
        prefill={{ title: 'Add it', status }}
        onClose={vi.fn()}
        onCreated={vi.fn()}
      />
    </AppProviders>,
  );
  const form = within(await screen.findByRole('dialog', { name: /New ticket/ }));
  await userEvent.click(form.getByRole('button', { name: 'Create' }));
  await vi.waitFor(() => {
    expect(api.requests(CREATE)).toHaveLength(1);
  });
  return (await api.requests(CREATE)[0]?.clone().json()) as Record<string, unknown>;
}

describe('the status the New ticket dialog is prefilled with', () => {
  it.each(['in-planning', 'in-progress'] as const)(
    'falls back to Backlog for %s, which would leave a ticket in a run column with no run',
    async (status) => {
      expect(await create(status)).not.toHaveProperty('status');
    },
  );

  it('keeps Planned', async () => {
    expect(await create('planned')).toMatchObject({ status: 'planned' });
  });
});
