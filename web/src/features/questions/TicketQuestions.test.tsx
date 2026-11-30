import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { PROJECT_ID, boardServer, entry, ticket } from '../../test/boardServer';
import { json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';

const QUESTIONS = `/api/v1/projects/${PROJECT_ID}/questions`;

async function questionsTab() {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = within(await screen.findByRole('dialog', { name: 'Ticket ARC-0001' }));
  await userEvent.click(await panel.findByRole('tab', { name: /Questions/ }));
  return within(panel.getByRole('tabpanel', { name: /Questions/ }));
}

describe('TicketQuestions', () => {
  it('lists the open questions the ticket waits for', async () => {
    const waiting = ticket({ openQuestions: [{ key: 'ARC-Q0003', title: 'Which store?' }] });
    boardServer({ entries: [entry(waiting)] });
    renderApp('/board');

    const tab = await questionsTab();
    expect(screen.getByRole('tab', { name: 'Questions (1)' })).toBeInTheDocument();
    expect(tab.getByRole('link', { name: /ARC-Q0003 Which store\?/ })).toHaveAttribute(
      'href',
      '/questions?question=ARC-Q0003',
    );
    expect(tab.getByRole('link', { name: 'All questions about ARC-0001' })).toHaveAttribute(
      'href',
      '/questions?ticket=ARC-0001',
    );
  });

  it('asks a question about the ticket from its tab', async () => {
    const { api } = boardServer();
    api.set(`POST ${QUESTIONS}`, () =>
      json(201, {
        question: {
          key: 'ARC-Q0001',
          id: '0190a0b0-0000-7000-8000-00000000f001',
          projectId: PROJECT_ID,
          number: 1,
          title: 'Which store?',
          description: '',
          state: 'open',
          tags: [],
          tickets: [{ key: 'ARC-0001', title: 'Show the board', status: 'backlog' }],
          dependsOn: [],
          waitingOn: [],
          ready: true,
          originName: 'tester',
          originKind: 'human',
          researched: false,
          optionCount: 0,
          createdById: '0190a0b0-0000-7000-8000-0000000000c1',
          createdAt: 1,
          updatedAt: 1,
          version: 1,
        },
        research: [],
        comments: [],
      }),
    );
    renderApp('/board');

    const tab = await questionsTab();
    expect(tab.getByText(/No open question/)).toBeInTheDocument();
    await userEvent.click(tab.getByRole('button', { name: 'Ask a question' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Ask about ARC-0001' }));
    expect(dialog.getByRole('combobox', { name: 'Tickets' })).toHaveValue('ARC-0001');
    expect(dialog.getByRole('textbox', { name: 'Occasion' })).toHaveValue('Ticket ARC-0001');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Title' }), 'Which store?');
    await userEvent.click(dialog.getByRole('button', { name: 'Ask' }));

    const [sent] = api.requests(`POST ${QUESTIONS}`);
    expect(await sent?.json()).toEqual({
      title: 'Which store?',
      occasion: 'Ticket ARC-0001',
      tags: [],
      tickets: ['ARC-0001'],
    });
    expect(screen.queryByRole('dialog', { name: 'Ask about ARC-0001' })).not.toBeInTheDocument();
  });
});
