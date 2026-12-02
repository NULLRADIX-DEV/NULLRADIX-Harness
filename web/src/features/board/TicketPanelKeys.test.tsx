import { screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';

function server() {
  return boardServer({
    entries: [
      entry(ticket({ number: 1, title: 'One' })),
      entry(ticket({ number: 2, title: 'Two', status: 'in-progress', column: 'in-progress' })),
      entry(ticket({ number: 3, title: 'Three' })),
      entry(ticket({ number: 4, title: 'Four' })),
    ],
  });
}

describe('ticket panel keys', () => {
  it('moves J and K through the column of the open ticket', async () => {
    server();
    const { router } = renderApp('/board?ticket=ARC-0001');
    await screen.findByRole('dialog', { name: 'Ticket ARC-0001' });
    await screen.findByText('Four');

    await userEvent.keyboard('j');
    await screen.findByRole('dialog', { name: 'Ticket ARC-0003' });
    expect(router.state.location.search).toBe('?ticket=ARC-0003');

    await userEvent.keyboard('j');
    await screen.findByRole('dialog', { name: 'Ticket ARC-0004' });
    await userEvent.keyboard('j');
    expect(screen.getByRole('dialog', { name: 'Ticket ARC-0004' })).toBeInTheDocument();

    await userEvent.keyboard('kk');
    await screen.findByRole('dialog', { name: 'Ticket ARC-0001' });
    await userEvent.keyboard('k');
    expect(screen.getByRole('dialog', { name: 'Ticket ARC-0001' })).toBeInTheDocument();
  });

  it('leaves J and K to the title field while typing', async () => {
    server();
    renderApp('/board?ticket=ARC-0001');
    const title = await screen.findByRole('textbox', { name: 'Title' });
    await userEvent.click(title);
    await userEvent.keyboard('jk');
    expect(screen.getByRole('dialog', { name: 'Ticket ARC-0001' })).toBeInTheDocument();
  });
});
