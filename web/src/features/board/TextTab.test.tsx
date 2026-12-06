import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { boardServer, entry, step, ticket } from '../../test/boardServer';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import type { Ticket } from '../tickets/queries';

vi.mock('mermaid', () => ({
  default: {
    initialize: vi.fn(),
    render: vi.fn((_id: string, source: string) =>
      Promise.resolve({
        svg: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 90 40"><text>${String(source.length)}</text></svg>`,
      }),
    ),
  },
}));

const KEY = 'ARC-0001';
const BASE = `/api/v1/tickets/${KEY}`;

function server(overrides: Partial<Ticket>) {
  return boardServer({
    entries: [entry(ticket(overrides)), entry(ticket({ number: 12, title: 'Login page' }))],
  });
}

async function openTicket(key = KEY) {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: new RegExp(key) }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${key}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  return within(panel);
}

async function lastBody(requests: Request[]): Promise<unknown> {
  return requests.at(-1)?.clone().json();
}

describe('TextTab', () => {
  it('renders the description as Markdown', async () => {
    server({ description: '## Goal\n\nShip **today**.' });
    renderApp('/board');
    const panel = await openTicket();
    expect(await panel.findByRole('heading', { name: 'Goal' })).toBeInTheDocument();
    expect(panel.getByText('today').tagName).toBe('STRONG');
  });

  it('ticks a checklist box and saves the text back', async () => {
    const { api } = server({ acceptance: '- [ ] tests pass\n- [x] reviewed' });
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: /Acceptance/ }));
    const [first, second] = await within(panel.getByRole('tabpanel')).findAllByRole('checkbox');
    expect(first).not.toBeChecked();
    expect(second).toBeChecked();

    await userEvent.click(first ?? document.body);
    await waitFor(() => {
      expect(api.requests(`PATCH ${BASE}`)).toHaveLength(1);
    });
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      version: 1,
      acceptance: '- [x] tests pass\n- [x] reviewed',
    });
    await waitFor(() => {
      expect(within(panel.getByRole('tabpanel')).getAllByRole('checkbox')[0]).toBeChecked();
    });

    await userEvent.click(
      within(panel.getByRole('tabpanel')).getAllByRole('checkbox')[1] ?? document.body,
    );
    await waitFor(() => {
      expect(api.requests(`PATCH ${BASE}`)).toHaveLength(2);
    });
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      version: 2,
      acceptance: '- [x] tests pass\n- [ ] reviewed',
    });
  });

  it('ticks the line of the box, not a look-alike in code', async () => {
    const { api } = server({ description: '    - [ ] code, not a task\n\n- [ ] real' });
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(
      await within(panel.getByRole('tabpanel')).findByRole('checkbox', { name: 'real' }),
    );
    await waitFor(() => {
      expect(api.requests(`PATCH ${BASE}`)).toHaveLength(1);
    });
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      version: 1,
      description: '    - [ ] code, not a task\n\n- [x] real',
    });
  });

  it('keeps a box locked that raw HTML in the text made', async () => {
    const { api } = server({ acceptance: '<input type="checkbox" data-task="0">\n\n- [ ] item' });
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: /Acceptance/ }));
    const [fake, real] = await within(panel.getByRole('tabpanel')).findAllByRole('checkbox');
    expect(fake).toBeDisabled();
    expect(real).toBeEnabled();
    await userEvent.click(fake ?? document.body);
    expect(api.requests(`PATCH ${BASE}`)).toHaveLength(0);
  });

  it('reports a tick on a changed ticket as a conflict', async () => {
    const { api } = server({ description: '- [ ] one' });
    api.set(`PATCH ${BASE}`, () => problem(409, 'version-conflict', 'the ticket changed'));
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(
      await within(panel.getByRole('tabpanel')).findByRole('checkbox', { name: 'one' }),
    );
    expect(await panel.findByRole('alertdialog', { name: 'Save conflict' })).toHaveTextContent(
      'Description not saved yet.',
    );
    expect(
      within(panel.getByRole('tabpanel')).getByRole('checkbox', { name: 'one' }),
    ).not.toBeChecked();
  });

  it('does not save while a pasted image is still uploading', async () => {
    const { api } = server({ plan: '' });
    api.set('POST /api/v1/images', () => new Promise<Response>(() => undefined));
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: /Plan/ }));
    await userEvent.click(
      within(panel.getByRole('tabpanel')).getByRole('button', { name: 'Edit' }),
    );
    const box = await panel.findByRole('textbox', { name: 'Plan' });
    fireEvent.paste(box, {
      clipboardData: {
        files: [new File([new Uint8Array([1])], 'shot.png', { type: 'image/png' })],
        getData: () => '',
      },
    });
    expect(panel.getByRole('button', { name: 'Save (Ctrl+Enter)' })).toBeDisabled();
    await userEvent.keyboard('{Control>}{Enter}{/Control}');
    expect(api.requests(`PATCH ${BASE}`)).toHaveLength(0);
  });

  it('opens a linked ticket in place', async () => {
    server({ description: 'Needs #ARC-12 first.' });
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('link', { name: '#ARC-12' }));
    expect(await screen.findByRole('dialog', { name: 'Ticket ARC-0012' })).toBeInTheDocument();
  });

  it('suggests tickets of the board while editing and saves the key', async () => {
    const { api } = server({ plan: '' });
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: /Plan/ }));
    await userEvent.click(
      within(panel.getByRole('tabpanel')).getByRole('button', { name: 'Edit' }),
    );
    const box = await panel.findByRole('textbox', { name: 'Plan' });
    await userEvent.type(box, 'After #log');
    const option = await panel.findByRole('option', { name: /ARC-0012 Login page/ });
    expect(panel.queryByRole('option', { name: /ARC-0001/ })).not.toBeInTheDocument();
    await userEvent.click(option);
    await userEvent.keyboard('{Control>}{Enter}{/Control}');
    await waitFor(() => {
      expect(api.requests(`PATCH ${BASE}`)).toHaveLength(1);
    });
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      version: 1,
      plan: 'After #ARC-0012 ',
    });
  });

  it('draws the diagram tab and edits its Mermaid source with a live drawing', async () => {
    const { api } = server({ diagram: 'graph TD; A-->B' });
    renderApp('/board');
    const panel = await openTicket();
    const tab = panel.getByRole('tab', { name: /Diagram/ });
    await userEvent.click(tab);
    expect(await panel.findByRole('img', { name: 'ARC-0001 Diagram' })).toBeInTheDocument();

    await userEvent.click(
      within(panel.getByRole('tabpanel')).getByRole('button', { name: 'Edit' }),
    );
    const box = await panel.findByRole('textbox', { name: 'Diagram' });
    await userEvent.clear(box);
    await userEvent.type(box, 'graph LR; X-->Y');
    const preview = panel.getByRole('region', { name: 'Preview' });
    expect(
      await within(preview).findByRole('img', { name: 'ARC-0001 Diagram' }),
    ).toBeInTheDocument();
    await userEvent.click(panel.getByRole('button', { name: 'Save (Ctrl+Enter)' }));
    await waitFor(() => {
      expect(api.requests(`PATCH ${BASE}`)).toHaveLength(1);
    });
    expect(await lastBody(api.requests(`PATCH ${BASE}`))).toEqual({
      version: 1,
      diagram: 'graph LR; X-->Y',
    });
  });
});

describe('step guidance', () => {
  it('renders as Markdown like legacy', async () => {
    boardServer({
      entries: [
        entry(ticket({ stepsTotal: 1 }), [
          { ...step(1, 'Write it'), detail: 'Use **care** here.' },
        ]),
      ],
    });
    renderApp('/board');
    const panel = await openTicket();
    await userEvent.click(panel.getByRole('tab', { name: /Steps/ }));
    await userEvent.click(panel.getByText('Guidance'));
    expect(panel.getByText('care').tagName).toBe('STRONG');
  });
});
