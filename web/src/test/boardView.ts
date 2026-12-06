import { fireEvent, screen, within } from '@testing-library/react';
import type { Ticket } from '../features/tickets/queries';
import { boardServer, entry, ticket } from './boardServer';
import { renderApp } from './renderApp';
import { dispatchRun } from './runFixtures';

// The key of the ticket with this number in the fake board.
export function key(number: number): string {
  return `ARC-${String(number).padStart(4, '0')}`;
}

// Renders the board with tickets numbered from 1, titled "Card 1" and on, and waits for the first.
export async function setupBoard(
  overrides: Record<number, Partial<Ticket>> = {},
  count = 3,
  prepare: (server: ReturnType<typeof boardServer>) => void = () => undefined,
) {
  const entries = Array.from({ length: count }, (_, at) =>
    entry(ticket({ number: at + 1, title: `Card ${String(at + 1)}`, ...overrides[at + 1] })),
  );
  const server = boardServer({ entries });
  prepare(server);
  renderApp('/board');
  await screen.findByText('Card 1');
  return server;
}

export function card(title: string) {
  const found = screen.getByText(title).closest<HTMLElement>('article');
  if (found === null) throw new Error('no card');
  return found;
}

export function region(name: string) {
  return screen.getByRole('region', { name });
}

// The button of a card that opens it and takes the focus.
export function opener(title: string) {
  return within(card(title)).getByRole('button', { name: new RegExp(title) });
}

// Ctrl+click on each card, which adds it to the selection.
export function select(...titles: string[]) {
  for (const title of titles) fireEvent.click(opener(title), { ctrlKey: true });
}

// A run that is going now and holds the ticket with this number.
export function runOn(number: number) {
  const base = dispatchRun();
  return dispatchRun({
    status: 'running',
    finishedAt: null,
    label: `${key(number)} work`,
    ...(base.dispatch ? { dispatch: { ...base.dispatch, subjectKey: key(number) } } : {}),
  });
}
