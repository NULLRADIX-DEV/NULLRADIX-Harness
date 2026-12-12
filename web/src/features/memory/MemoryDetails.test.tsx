import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json, problem } from '../../test/fakeApi';
import { DETAIL, ENTRY_ID, LIST, entry, memoryServer } from '../../test/memoryServer';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import { DETAIL_HINTS, parseOrigin } from './details';

const DETAILED = {
  why: 'Lockfiles differ **between** managers.',
  howToApply: 'Run pnpm install first.',
  description: 'Use pnpm for installs',
};

describe('memory origin text', () => {
  it('reads kind and id and refuses anything else', () => {
    expect(parseOrigin('run:r-1')).toEqual({ kind: 'run', id: 'r-1' });
    expect(parseOrigin('session:s:2')).toEqual({ kind: 'session', id: 's:2' });
    expect(parseOrigin('claude-session:7f3e')).toEqual({ kind: 'claude-session', id: '7f3e' });
    for (const bad of [null, undefined, '', 'run', 'run:', ':x', 'robot:1']) {
      expect(parseOrigin(bad)).toBeNull();
    }
  });

  it('hints at why and how for rules, decisions and experiences but not for docs', () => {
    for (const kind of ['rule', 'decision', 'experience'] as const) {
      expect(DETAIL_HINTS[kind].why).not.toBe('');
      expect(DETAIL_HINTS[kind].howToApply).not.toBe('');
    }
    expect(DETAIL_HINTS.doc).toEqual({ why: '', howToApply: '' });
  });
});

function renderOrigin(originRef: string) {
  memoryServer({ [`GET ${DETAIL}`]: () => json(200, entry({ originRef })) });
  return renderApp(`/memory?entry=${ENTRY_ID}`);
}

describe('memory entry details', () => {
  it('shows why, how to apply, description and a session as a link', async () => {
    memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ ...DETAILED, originRef: 'session:s-1' })),
    });
    renderApp(`/memory?entry=${ENTRY_ID}`);

    const why = within(await screen.findByRole('region', { name: 'Why' }));
    expect(await why.findByText('between', { selector: 'strong' })).toBeInTheDocument();
    const how = within(screen.getByRole('region', { name: 'How to apply' }));
    expect(await how.findByText('Run pnpm install first.')).toBeInTheDocument();
    expect(screen.getByText('Use pnpm for installs')).toBeInTheDocument();
    const link = screen.getByRole('link', { name: /Session s-1/ });
    expect(link).toHaveAttribute('href', '/sessions/s-1');
  });

  it('shows a run and a Claude session as plain text', async () => {
    for (const [originRef, text] of [
      ['run:r-9', 'Run r-9'],
      ['claude-session:7f3e', 'Claude session 7f3e'],
    ] as const) {
      const { unmount } = renderOrigin(originRef);
      const origin = await screen.findByText('Written by');
      expect(origin.nextElementSibling).toHaveTextContent(text);
      expect(screen.queryByRole('link', { name: new RegExp(text) })).not.toBeInTheDocument();
      unmount();
    }
  });

  it('shows nothing extra for an entry without them', async () => {
    memoryServer();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await screen.findByRole('heading', { name: 'Use pnpm' });
    expect(screen.queryByRole('region', { name: 'Why' })).not.toBeInTheDocument();
    expect(screen.queryByText('Written by')).not.toBeInTheDocument();
    expect(screen.queryByText('Description')).not.toBeInTheDocument();
  });
});

describe('memory edit with details', () => {
  it('shows the fields filled, hints per kind when empty, and sends what changed', async () => {
    const api = memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ ...DETAILED, originRef: 'run:r-1' })),
      [`PATCH ${DETAIL}`]: () => json(200, entry({ version: 4 })),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    const why = form.getByRole('textbox', { name: /^Why/ });
    const how = form.getByRole('textbox', { name: /^How to apply/ });
    const description = form.getByRole('textbox', { name: /^Description/ });
    expect(why).toHaveValue(DETAILED.why);
    expect(description).toHaveValue(DETAILED.description);
    await user.clear(why);
    await user.clear(how);
    await user.type(description, ' now');
    await user.click(form.getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(screen.queryByRole('form', { name: 'Edit the entry' })).not.toBeInTheDocument();
    });
    const [sent] = api.requests(`PATCH ${DETAIL}`);
    // a cleared field goes as blank text, which clears it on the daemon
    expect(await sent?.json()).toEqual({
      why: '',
      howToApply: '',
      description: 'Use pnpm for installs now',
      version: 3,
    });
  });

  it('hints at the text for the kind of the entry and none for a doc', async () => {
    memoryServer();
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    expect(form.getByRole('textbox', { name: /^Why/ })).toHaveAttribute(
      'placeholder',
      DETAIL_HINTS.rule.why,
    );
    await choose(form.getByRole('combobox', { name: 'Kind' }), 'Doc');
    expect(form.getByRole('textbox', { name: /^Why/ }).getAttribute('placeholder') ?? '').toBe('');
    await choose(form.getByRole('combobox', { name: 'Kind' }), 'Decision');
    expect(form.getByRole('textbox', { name: /^How to apply/ })).toHaveAttribute(
      'placeholder',
      DETAIL_HINTS.decision.howToApply,
    );
  });

  it('puts a refusal of the description under its field', async () => {
    memoryServer({
      [`PATCH ${DETAIL}`]: () =>
        problem(422, 'memory-description-invalid', 'one line', [
          { field: 'description', message: 'the description is one line' },
        ]),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    const description = form.getByRole('textbox', { name: /^Description/ });
    await user.type(description, 'text');
    await user.click(form.getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(description).toHaveAccessibleDescription('the description is one line');
    });
  });
});

describe('memory create with details', () => {
  it('sends the filled fields and leaves blank ones out', async () => {
    const api = memoryServer({ [`POST ${LIST}`]: () => json(201, entry()) });
    const user = userEvent.setup();
    renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: 'New entry' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New memory entry' }));
    await user.type(dialog.getByRole('textbox', { name: 'Title' }), 'Use pnpm');
    await user.type(dialog.getByRole('textbox', { name: /Body/ }), 'Run pnpm.');
    await user.type(dialog.getByRole('textbox', { name: /^Description/ }), ' Installs ');
    await user.type(dialog.getByRole('textbox', { name: /^Why/ }), 'Lockfiles.');
    await user.click(dialog.getByRole('button', { name: 'Create' }));

    await waitFor(() => {
      expect(api.requests(`POST ${LIST}`)).toHaveLength(1);
    });
    expect(await api.requests(`POST ${LIST}`)[0]?.json()).toEqual({
      kind: 'knowledge',
      title: 'Use pnpm',
      body: 'Run pnpm.',
      tags: [],
      always: false,
      scope: 'global',
      description: 'Installs',
      why: 'Lockfiles.',
    });
  });
});
