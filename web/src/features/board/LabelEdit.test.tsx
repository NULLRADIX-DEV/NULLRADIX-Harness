import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { labelEdit } from './editStore';

afterEach(() => {
  labelEdit.stop('ARC-0001');
});

const PATCH = 'PATCH /api/v1/tickets/ARC-0001';

async function setup(labels: string[] = ['bug']) {
  const server = boardServer({
    entries: [
      entry(ticket({ number: 1, title: 'Label me', labels })),
      entry(ticket({ number: 2, title: 'Other', labels: ['ui', 'docs'] })),
    ],
  });
  renderApp('/board');
  const card = (await screen.findByText('Label me')).closest<HTMLElement>('article');
  if (card === null) throw new Error('no card');
  return { server, card };
}

function trigger(card: HTMLElement) {
  return within(card).getByRole('button', {
    name: /^(Labels .*, change|Add a label)$/,
  });
}

function savedLabels(server: ReturnType<typeof boardServer>) {
  return server.entries.get('ARC-0001')?.ticket.labels;
}

function counting(server: ReturnType<typeof boardServer>) {
  const patch = vi.fn();
  const real = server.api.get(PATCH);
  server.api.set(PATCH, (request) => {
    patch();
    return real?.(request) ?? problem(500, 'boom', 'no');
  });
  return patch;
}

describe('labels on a card', () => {
  it('opens from the chips with the known labels checked as on the ticket', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    await user.click(trigger(card));
    const pop = screen.getByRole('group', { name: 'Labels of ARC-0001' });
    const options = within(pop).getAllByRole('option');
    expect(options.map((each) => each.textContent)).toEqual(['bug', 'docs', 'ui']);
    expect(options.map((each) => each.getAttribute('aria-selected'))).toEqual([
      'true',
      'false',
      'false',
    ]);
    expect(within(pop).getByRole('textbox')).toHaveFocus();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(card).not.toHaveAttribute('data-selected');
  });

  it('opens on L while the card is focused and closes on Escape', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    within(card)
      .getByRole('button', { name: /Label me/ })
      .focus();
    await user.keyboard('l');
    expect(await screen.findByRole('group', { name: 'Labels of ARC-0001' })).toBeInTheDocument();
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('group', { name: 'Labels of ARC-0001' })).toBeNull();
    expect(trigger(card)).toHaveFocus();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('opens from the plus of a card without labels', async () => {
    const user = userEvent.setup();
    const { card } = await setup([]);
    await user.click(within(card).getByRole('button', { name: 'Add a label' }));
    expect(screen.getByRole('group', { name: 'Labels of ARC-0001' })).toBeInTheDocument();
  });

  it('toggles with the arrows and Space, saving once on close with one toast', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    const patch = counting(server);
    await user.click(trigger(card));
    await user.keyboard('{ArrowDown}');
    expect(screen.getByRole('option', { name: 'bug' })).toHaveFocus();
    await user.keyboard('{ArrowDown}');
    expect(screen.getByRole('option', { name: 'docs' })).toHaveFocus();
    await user.keyboard(' ');
    await user.keyboard('{ArrowDown} ');
    await user.keyboard('{ArrowUp} ');
    expect(patch).not.toHaveBeenCalled();
    await user.keyboard('{Escape}');
    await screen.findAllByText('ARC-0001 labels updated');
    expect(patch).toHaveBeenCalledOnce();
    expect(savedLabels(server)).toEqual(['bug', 'ui']);
    expect(await within(card).findByText('ui')).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('adds a typed name that does not exist, and an existing one without a duplicate', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    await user.click(trigger(card));
    await user.type(screen.getByRole('textbox'), 'brand new{Enter}');
    expect(screen.getByRole('option', { name: 'brand new' })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await user.type(screen.getByRole('textbox'), 'DOCS{Enter}');
    await user.type(screen.getByRole('textbox'), 'bug{Enter}');
    await user.keyboard('{Escape}');
    await screen.findAllByText('ARC-0001 labels updated');
    expect(savedLabels(server)).toEqual(['bug', 'brand new', 'docs']);
  });

  it('filters the list and offers to add the typed name', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    await user.click(trigger(card));
    await user.type(screen.getByRole('textbox'), 'do');
    expect(screen.getAllByRole('option').map((each) => each.textContent)).toEqual(['docs']);
    await user.type(screen.getByRole('textbox'), 'zz');
    expect(screen.getByText('Press Enter to add dozz')).toBeInTheDocument();
  });

  it('removes the last label on Backspace in the empty field', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup(['bug', 'docs']);
    await user.click(trigger(card));
    await user.keyboard('{Backspace}');
    expect(screen.getByRole('option', { name: 'docs' })).toHaveAttribute('aria-selected', 'false');
    await user.keyboard('{Escape}');
    await screen.findAllByText('ARC-0001 labels updated');
    expect(savedLabels(server)).toEqual(['bug']);
  });

  it('sends nothing when the list ends up as it was', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    const patch = counting(server);
    await user.click(trigger(card));
    await user.click(screen.getByRole('option', { name: 'ui' }));
    await user.click(screen.getByRole('option', { name: 'ui' }));
    await user.keyboard('{Escape}');
    expect(patch).not.toHaveBeenCalled();
  });

  it('saves after a short idle while open', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    await user.click(trigger(card));
    await user.click(screen.getByRole('option', { name: 'ui' }));
    await screen.findAllByText('ARC-0001 labels updated');
    expect(savedLabels(server)).toEqual(['bug', 'ui']);
    expect(screen.getByRole('group', { name: 'Labels of ARC-0001' })).toBeInTheDocument();
  });

  it('restores the previous labels with Undo', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    await user.click(trigger(card));
    await user.click(screen.getByRole('option', { name: 'docs' }));
    await user.keyboard('{Escape}');
    await screen.findAllByText('ARC-0001 labels updated');
    expect(savedLabels(server)).toEqual(['bug', 'docs']);
    await user.click(screen.getByRole('button', { name: 'Undo' }));
    await waitFor(() => {
      expect(savedLabels(server)).toEqual(['bug']);
    });
  });

  it('keeps the labels and shows a danger toast on a version conflict', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    server.api.set(PATCH, () => problem(409, 'version-conflict', 'the ticket changed'));
    await user.click(trigger(card));
    await user.click(screen.getByRole('option', { name: 'ui' }));
    await user.keyboard('{Escape}');
    expect(await screen.findByRole('alert')).toHaveTextContent('changed in the meantime');
    expect(savedLabels(server)).toEqual(['bug']);
    expect(within(card).queryByText('ui')).toBeNull();
  });

  it('is not selecting the card, opening the panel or starting a drag', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    await user.keyboard('{Control>}');
    await user.click(trigger(card));
    await user.keyboard('{/Control}');
    expect(card).not.toHaveAttribute('data-selected');
    expect(screen.queryByRole('dialog')).toBeNull();
    await user.click(screen.getByRole('option', { name: 'ui' }));
    await user.keyboard('{Escape}');
    expect(card).not.toHaveAttribute('data-selected');
    expect(card.getAttribute('data-dragging')).toBeNull();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('still opens the panel at once from a click on the card', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    await user.click(within(card).getByText('Label me'));
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });
});
