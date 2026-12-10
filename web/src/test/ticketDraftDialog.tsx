import { act, screen, within, type BoundFunctions, type queries } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { expect } from 'vitest';
import { DRAFT_STORAGE_PREFIX } from '../features/ticketDrafts/draftStore';
import { BOARD_ID, boardServer, entry, ticket } from './boardServer';
import { FakeEventSource } from './eventSource';
import { gate } from './gate';
import { knownValueRoutes } from './knownValues';
import { DRAFT_RUN_ID, draftDto, draftItem, ticketDraftServer } from './ticketDraftServer';

export const TITLE = 'Tickets from text';
export const STORAGE_KEY = `${DRAFT_STORAGE_PREFIX}${BOARD_ID}`;

export const THREE = [
  draftItem('Add the login form', { labels: ['ui'] }),
  draftItem('Check the password', { dependsOn: [0] }),
  draftItem('Lock the account', {
    dependsOn: [0, 1],
    acceptance: '- [ ] the sixth try is refused',
  }),
];

export function setup() {
  const server = boardServer({ entries: [entry(ticket())] });
  for (const [route, handler] of Object.entries(knownValueRoutes())) server.api.set(route, handler);
  return { server, drafts: ticketDraftServer(server.api) };
}

// A ready draft the page resumes from the browser store.
export function readyDraft(
  drafts: ReturnType<typeof ticketDraftServer>,
  items = THREE,
  dropped: { index: number; reason: string }[] = [],
) {
  window.localStorage.setItem(STORAGE_KEY, DRAFT_RUN_ID);
  drafts.draft = draftDto({ state: 'ready', drafts: items, dropped });
}

export async function openFromMenu() {
  await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
  await userEvent.click(screen.getByRole('menuitem', { name: TITLE }));
  return within(await screen.findByRole('dialog', { name: TITLE }));
}

export type Scope = BoundFunctions<typeof queries>;

let sequence = 0;

// The daemon tells the page a run changed, which reads the draft again.
export function runChanged() {
  sequence += 1;
  act(() => {
    FakeEventSource.latest().emit(
      'change',
      { seq: sequence, entity: 'run', entityId: 'x', op: 'update', at: 1 },
      String(sequence),
    );
  });
}

export async function generate(dialog: Scope, text = 'Build a login') {
  await userEvent.click(dialog.getByRole('textbox', { name: 'Description' }));
  await userEvent.paste(text);
  await userEvent.click(dialog.getByRole('button', { name: 'Generate tickets' }));
}

export function rowsOf(dialog: Scope): HTMLElement[] {
  return within(dialog.getByRole('list', { name: 'Tickets' })).getAllByRole('listitem');
}

export function rowAt(rows: HTMLElement[], at: number): HTMLElement {
  const row = rows[at];
  if (row === undefined) throw new Error(`no row at ${String(at)}`);
  return row;
}

export function titlesOf(dialog: Scope): (string | null)[] {
  return rowsOf(dialog).map((row) => row.querySelector('strong')?.textContent ?? null);
}

// The button of the tile at a 0-based position.
export function tileAt(dialog: Scope, at: number): HTMLElement {
  return within(rowAt(rowsOf(dialog), at)).getByRole('button');
}

export async function selectTile(dialog: Scope, at: number) {
  await userEvent.click(tileAt(dialog, at));
}

// The detail of the selected draft.
export function detailOf(dialog: Scope) {
  return within(dialog.getByRole('region', { name: /^Ticket #\d+$/ }));
}

// Holds the answer of a Create, so one that was started shows as a review waiting for the daemon.
export function holdCreate(drafts: ReturnType<typeof ticketDraftServer>) {
  const held = gate();
  drafts.holds.set('accept', held.opened);
  return held;
}

// Add ticket is off while a Create is under way; the query tells its observers a task later.
export async function expectNoCreateStarted(dialog: Scope) {
  await act(async () => {
    await new Promise<void>((resolve) => {
      setTimeout(resolve, 0);
    });
  });
  expect(dialog.getByRole('button', { name: 'Add ticket' })).toBeEnabled();
}
