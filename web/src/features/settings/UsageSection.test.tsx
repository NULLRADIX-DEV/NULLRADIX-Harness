import { screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, interfaceServer, json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { USAGE_READING_KEY } from '../../shared/lib/interfaceSettings';
import { usageHint } from './UsageSection';

const SWITCH = 'Read Claude usage limits';

function serve(seed: Parameters<typeof interfaceServer>[0] = { saved: true }) {
  const server = interfaceServer(seed);
  fakeApi(server.routes);
  return server;
}

function toggle() {
  return screen.getByRole('switch', { name: SWITCH });
}

function understood() {
  return screen.getByRole('checkbox', { name: 'Understood, I want to read the usage limits.' });
}

describe('Usage settings', () => {
  it('keeps the switch off until the warning is marked as understood', async () => {
    const server = serve();
    renderApp('/settings#usage');
    expect(await screen.findByText(/undocumented Anthropic endpoint/)).toBeVisible();
    await waitFor(() => {
      expect(understood()).toBeEnabled();
    });
    expect(toggle()).toBeDisabled();
    expect(screen.getByText(usageHint(false))).toBeVisible();
    await userEvent.click(understood());
    expect(toggle()).toBeEnabled();
    await userEvent.click(understood());
    expect(toggle()).toBeDisabled();
    expect(server.patches).toEqual([]);
  });

  it('turns the reading on after the agreement and hides the warning', async () => {
    const server = serve();
    const { queryClient } = renderApp('/settings#usage');
    const key = USAGE_READING_KEY;
    queryClient.setQueryData(key, { enabled: false, items: [] });
    await waitFor(() => {
      expect(understood()).toBeEnabled();
    });
    await userEvent.click(understood());
    await userEvent.click(toggle());
    expect(toggle()).toBeChecked();
    expect(screen.queryByText(/undocumented Anthropic endpoint/)).not.toBeInTheDocument();
    expect(
      screen.queryByRole('checkbox', { name: 'Understood, I want to read the usage limits.' }),
    ).not.toBeInTheDocument();
    expect(screen.getByText(usageHint(true))).toBeVisible();
    await waitFor(() => {
      expect(server.state().claudeUsage).toBe(true);
    });
    expect(server.patches).toEqual([{ claudeUsage: true }]);
    await waitFor(() => {
      expect(queryClient.getQueryState(key)?.isInvalidated).toBe(true);
    });
  });

  it('turns it off without a confirmation and asks for the agreement again', async () => {
    const server = serve({ saved: true, claudeUsage: true });
    renderApp('/settings#usage');
    await waitFor(() => {
      expect(toggle()).toBeChecked();
    });
    expect(
      screen.queryByRole('checkbox', { name: 'Understood, I want to read the usage limits.' }),
    ).not.toBeInTheDocument();
    expect(toggle()).toBeEnabled();
    await userEvent.click(toggle());
    expect(toggle()).not.toBeChecked();
    await waitFor(() => {
      expect(server.state().claudeUsage).toBe(false);
    });
    expect(server.patches).toEqual([{ claudeUsage: false }]);
    expect(understood()).not.toBeChecked();
    expect(toggle()).toBeDisabled();
  });

  it('locks everything until the daemon has said what is set', async () => {
    const server = interfaceServer({ saved: true, claudeUsage: true });
    let answer: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      answer = resolve;
    });
    fakeApi({
      ...server.routes,
      'GET /api/v1/settings/interface': async () => {
        await gate;
        return json(200, server.state());
      },
    });
    renderApp('/settings#usage');
    expect(
      await screen.findByRole('checkbox', { name: 'Understood, I want to read the usage limits.' }),
    ).toBeDisabled();
    expect(toggle()).toBeDisabled();
    answer();
    await waitFor(() => {
      expect(toggle()).toBeChecked();
    });
    expect(toggle()).toBeEnabled();
  });

  it('puts the switch back and shows the warning again when the daemon refuses', async () => {
    const server = interfaceServer({ saved: true });
    fakeApi({
      ...server.routes,
      'PATCH /api/v1/settings/interface': () =>
        problem(403, 'person-required', 'only a person can turn this on'),
    });
    renderApp('/settings#usage');
    await waitFor(() => {
      expect(understood()).toBeEnabled();
    });
    await userEvent.click(understood());
    await userEvent.click(toggle());
    expect(await screen.findByText('only a person can turn this on')).toBeVisible();
    await waitFor(() => {
      expect(toggle()).not.toBeChecked();
    });
    expect(screen.getByText(/undocumented Anthropic endpoint/)).toBeVisible();
    expect(understood()).not.toBeChecked();
    expect(toggle()).toBeDisabled();
  });

  it('shows the warning as a note with the facts, and ties the locked switch to it', async () => {
    serve();
    renderApp('/settings#usage');
    const note = await screen.findByRole('note');
    expect(note).toHaveTextContent('.credentials.json');
    expect(note).toHaveTextContent('api.anthropic.com/api/oauth/usage');
    expect(note).toHaveTextContent('about once a minute per account');
    expect(note).toHaveTextContent('after a failure it asks again sooner');
    expect(note).toHaveTextContent('may act without notice');
    await waitFor(() => {
      expect(understood()).toBeEnabled();
    });
    expect(toggle().getAttribute('aria-describedby')).toContain(note.id);
    await userEvent.click(understood());
    await userEvent.click(toggle());
    expect(screen.queryByRole('note')).not.toBeInTheDocument();
  });
});
