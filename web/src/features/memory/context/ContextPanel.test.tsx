import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json } from '../../../test/fakeApi';
import { PROJECT_ID, memoryServer } from '../../../test/memoryServer';
import { renderApp } from '../../../test/renderApp';
import type { ContextBudget, ContextPreview, ContextText } from './queries';

const PREVIEW = `/api/v1/memory/context/${PROJECT_ID}`;
const BUDGET = `${PREVIEW}/budget`;

function text(overrides: Partial<ContextText> = {}): ContextText {
  return {
    text: '## Memory\n\nOnly the run.',
    tokens: 1234,
    size: 500,
    limit: 32768,
    full: 2,
    lines: 3,
    leftOut: 0,
    largest: [
      { id: 'a', kind: 'rule', title: 'Big rule', form: 'full', tokens: 900 },
      { id: 'b', kind: 'doc', title: 'A line', form: 'line', tokens: 30 },
    ],
    ...overrides,
  };
}

function budget(overrides: Partial<ContextBudget> = {}): ContextBudget {
  return { tokens: 4000, custom: false, default: 4000, min: 200, max: 50000, ...overrides };
}

function preview(overrides: Partial<ContextPreview> = {}): ContextPreview {
  return {
    projectId: PROJECT_ID,
    budget: budget(),
    session: text({ text: 'NULLRADIX memory: hint\n\n## Memory\n\nSession text.', size: 700 }),
    run: text(),
    ...overrides,
  };
}

async function open() {
  const user = userEvent.setup();
  renderApp('/memory?project=ARC&view=context');
  await screen.findByRole('heading', { name: 'Largest parts' });
  return user;
}

describe('the context preview of a project', () => {
  it('shows the session text, its size and the largest parts', async () => {
    memoryServer({ [`GET ${PREVIEW}`]: () => json(200, preview()) });
    await open();
    expect(screen.getByText(/Session text\./)).toBeInTheDocument();
    expect(screen.getByText('~1,234')).toBeInTheDocument();
    expect(screen.getByText('700 of 32,768 units')).toBeInTheDocument();
    const largest = within(screen.getByRole('region', { name: 'Largest parts' }));
    expect(largest.getByText('Big rule')).toBeInTheDocument();
    expect(largest.getByText('line')).toBeInTheDocument();
    expect(screen.getByLabelText('Session text')).toHaveTextContent('Session text.');
    expect(screen.getByRole('region', { name: 'Text' })).toBeInTheDocument();
    expect(screen.getByText(/without board entries/)).toBeInTheDocument();
  });

  it('switches to the text of a run', async () => {
    memoryServer({ [`GET ${PREVIEW}`]: () => json(200, preview()) });
    const user = await open();
    await user.click(screen.getByRole('tab', { name: 'Run' }));
    expect(screen.getByText(/Only the run\./)).toBeInTheDocument();
    expect(screen.getByLabelText('Run text')).toHaveTextContent('Only the run.');
    expect(screen.queryByText(/Session text\./)).not.toBeInTheDocument();
    expect(screen.getByText('500 of 32,768 bytes')).toBeInTheDocument();
  });

  it('saves a budget and goes back to the default', async () => {
    let current = budget();
    const api = memoryServer({
      [`GET ${PREVIEW}`]: () => json(200, preview({ budget: current })),
      [`PUT ${BUDGET}`]: async (request) => {
        const body = (await request.json()) as { budget: number | null };
        current = body.budget === null ? budget() : budget({ tokens: body.budget, custom: true });
        return json(200, current);
      },
    });
    const user = await open();
    const field = screen.getByLabelText('Token budget for full entries');
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    // the range message goes into a region that is there before the value is wrong
    const form = field.closest('form');
    if (form === null) throw new Error('no budget form');
    const range = within(form).getByRole('status');
    expect(range).toBeEmptyDOMElement();
    await user.clear(field);
    await user.type(field, '100');
    expect(within(form).getByRole('status')).toBe(range);
    expect(range).toHaveTextContent(/Between 200 and 50,000 tokens/);
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(field).toBeInvalid();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    await user.clear(field);
    await user.type(field, '1500');
    expect(field).toBeValid();
    await user.click(screen.getByRole('button', { name: 'Save' }));
    await screen.findByDisplayValue('1500');
    expect(await api.requests(`PUT ${BUDGET}`)[0]?.clone().json()).toEqual({ budget: 1500 });
    await user.click(await screen.findByRole('button', { name: 'Use default' }));
    await screen.findByDisplayValue('4000');
    expect(await api.requests(`PUT ${BUDGET}`)[1]?.clone().json()).toEqual({ budget: null });
  });
});
