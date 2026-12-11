import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { notificationServer } from '../../test/notificationServer';
import { renderApp } from '../../test/renderApp';
import { sessionKeys } from '../session/queries';
import { SECTIONS, sectionMatches } from '../settings/sections';
import { NOTIFICATION_EVENTS, type NotificationSettings, type TelegramChat } from './queries';

// A made-up value; no real secret is used anywhere.
const SECRET = 'tk_made-up-value-for-tests';

const NTFY_SECRET = 'PUT /api/v1/settings/notifications/ntfy/secret';
const NTFY_CLEAR = 'DELETE /api/v1/settings/notifications/ntfy/secret';
const CHATS = 'GET /api/v1/notifications/telegram/chats';
const TEST = 'POST /api/v1/notifications/test';

interface Options {
  chats?: TelegramChat[];
  refuseSecret?: () => Response | null;
}

function serve(
  seed: Partial<NotificationSettings> = {},
  options: Options = {},
  more: Parameters<typeof fakeApi>[0] = {},
) {
  const server = notificationServer({ saved: true, ...seed }, options);
  const api = fakeApi({ ...server.routes, ...more });
  return { server, api };
}

async function open() {
  const view = renderApp('/settings#notifications');
  await waitFor(() => {
    expect(screen.getByRole('switch', { name: 'Quiet hours' })).toBeEnabled();
  });
  return view;
}

function card(name: 'ntfy' | 'Telegram' | 'Discord') {
  return within(screen.getByRole('region', { name }));
}

// A session that a code from the terminal confirms; the daemon asks for it until then.
function confirmable() {
  let elevatedUntil: number | null = null;
  return {
    routes: {
      'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil }),
      'POST /api/v1/auth/step-up': () => {
        elevatedUntil = Date.now() + 600_000;
        return json(200, { elevatedUntil });
      },
    },
    refuse: () =>
      elevatedUntil === null ? problem(403, 'step-up-required', 'confirm this change first') : null,
  };
}

async function confirmWithCode(scope: ReturnType<typeof card>) {
  await userEvent.type(scope.getByLabelText('Confirmation code'), 'ABC123');
  await userEvent.click(scope.getByRole('button', { name: 'Confirm' }));
}

const WITH_BOT_TOKEN: Partial<NotificationSettings> = {
  telegram: { enabled: false, chatId: '', events: ['question'], hasToken: true, ready: false },
};

const WITH_TOKEN: Partial<NotificationSettings> = {
  ntfy: {
    enabled: true,
    server: 'https://ntfy.sh',
    topic: 'nullradix-abc',
    events: [...NOTIFICATION_EVENTS],
    hasToken: true,
    ready: true,
  },
};

describe('the cards', () => {
  it('sit under Phone and chat with a name, a switch and a state each', async () => {
    serve();
    await open();
    expect(screen.getByRole('heading', { name: 'Phone and chat' })).toBeVisible();
    for (const name of ['ntfy', 'Telegram', 'Discord'] as const) {
      const scope = card(name);
      expect(scope.getByRole('heading', { name })).toBeVisible();
      expect(scope.getByText('Not set up')).toBeVisible();
      expect(scope.getByRole('switch', { name: `Enabled ${name}` })).not.toBeChecked();
    }
  });

  it('say Ready for a channel the daemon calls ready', async () => {
    serve({
      telegram: {
        enabled: true,
        chatId: '42',
        events: ['question'],
        hasToken: true,
        ready: true,
      },
    });
    await open();
    expect(card('Telegram').getByText('Ready')).toBeVisible();
    expect(card('ntfy').getByText('Not set up')).toBeVisible();
  });

  it('start with the ntfy server the daemon keeps', async () => {
    serve();
    await open();
    expect(card('ntfy').getByLabelText('Server')).toHaveValue('https://ntfy.sh');
  });

  it('save the enable switch of their own channel only', async () => {
    const { server } = serve();
    await open();
    await userEvent.click(card('Discord').getByRole('switch', { name: 'Enabled Discord' }));
    await waitFor(() => {
      expect(server.state().discord.enabled).toBe(true);
    });
    expect(server.patches).toEqual([{ discord: { enabled: true } }]);
  });

  it('are found by the filter words of the channels', () => {
    for (const word of ['Webhook URL', 'Bot token', 'Chat id', 'Generate', 'Phone and chat']) {
      const found = SECTIONS.filter((section) => sectionMatches(section, word));
      expect(found.map((section) => section.id)).toContain('notifications');
    }
  });
});

describe('the ntfy topic', () => {
  it('is generated as nullradix- and twelve letters or digits, and saved', async () => {
    const { server } = serve();
    await open();
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Generate' }));
    const topic = card('ntfy').getByLabelText<HTMLInputElement>('Topic').value;
    expect(topic).toMatch(/^nullradix-[a-z0-9]{12}$/);
    await waitFor(() => {
      expect(server.patches).toEqual([{ ntfy: { topic } }]);
    });
  });

  it('is typed and saved when the field is left', async () => {
    const { server } = serve();
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Topic'), 'my-topic');
    expect(server.patches).toEqual([]);
    await userEvent.tab();
    await waitFor(() => {
      expect(server.patches).toEqual([{ ntfy: { topic: 'my-topic' } }]);
    });
  });

  it('is saved with Enter', async () => {
    const { server } = serve();
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Topic'), 'my-topic{Enter}');
    await waitFor(() => {
      expect(server.patches).toEqual([{ ntfy: { topic: 'my-topic' } }]);
    });
  });

  it('says what the daemon refused at the field', async () => {
    const { api } = serve();
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(422, 'settings-invalid', 'the settings are not valid', [
        { field: 'ntfy.topic', message: 'Use letters, digits, - and _ only.' },
      ]),
    );
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Topic'), 'bad topic{Enter}');
    const field = card('ntfy').getByLabelText('Topic');
    await waitFor(() => {
      expect(field).toHaveAccessibleDescription('Use letters, digits, - and _ only.');
    });
    expect(field).toBeInvalid();
    expect(field).toHaveValue('');
  });
});

describe('the ntfy server', () => {
  it('is saved at once while no token is stored', async () => {
    const { server } = serve();
    await open();
    await userEvent.clear(card('ntfy').getByLabelText('Server'));
    await userEvent.type(card('ntfy').getByLabelText('Server'), 'https://ntfy.example.com{Enter}');
    await waitFor(() => {
      expect(server.patches).toEqual([{ ntfy: { server: 'https://ntfy.example.com' } }]);
    });
    expect(screen.queryByRole('group', { name: 'Change the server' })).toBeNull();
  });

  it('asks first when a token is stored, and Keep sends nothing', async () => {
    const { server } = serve(WITH_TOKEN);
    await open();
    const field = card('ntfy').getByLabelText('Server');
    await userEvent.clear(field);
    await userEvent.type(field, 'https://ntfy.example.com');
    await userEvent.tab();
    const ask = await screen.findByRole('group', { name: 'Change the server' });
    expect(ask).toHaveTextContent(
      'The access token is removed; enter it again for the new server.',
    );
    expect(server.patches).toEqual([]);
    await userEvent.click(within(ask).getByRole('button', { name: 'Keep the server' }));
    expect(screen.queryByRole('group', { name: 'Change the server' })).toBeNull();
    expect(field).toHaveValue('https://ntfy.sh');
    expect(server.patches).toEqual([]);
  });

  it('saves after the question is answered with Change, and the token is gone', async () => {
    const { server } = serve(WITH_TOKEN);
    await open();
    const field = card('ntfy').getByLabelText('Server');
    await userEvent.clear(field);
    await userEvent.type(field, 'https://ntfy.example.com{Enter}');
    const ask = await screen.findByRole('group', { name: 'Change the server' });
    await userEvent.click(within(ask).getByRole('button', { name: 'Change the server' }));
    await waitFor(() => {
      expect(server.patches).toEqual([{ ntfy: { server: 'https://ntfy.example.com' } }]);
    });
    expect(await card('ntfy').findByLabelText('Access token')).toHaveAttribute('type', 'password');
  });

  it('asks nothing when the server stays as it was', async () => {
    const { server } = serve(WITH_TOKEN);
    await open();
    await userEvent.click(card('ntfy').getByLabelText('Server'));
    await userEvent.tab();
    expect(screen.queryByRole('group', { name: 'Change the server' })).toBeNull();
    expect(server.patches).toEqual([]);
  });

  it('shows what the daemon refused at the field', async () => {
    const { api } = serve();
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(422, 'settings-invalid', 'the settings are not valid', [
        { field: 'ntfy.server', message: 'Use http or https and no user name.' },
      ]),
    );
    await open();
    const field = card('ntfy').getByLabelText('Server');
    await userEvent.type(field, 'x{Enter}');
    await waitFor(() => {
      expect(field).toHaveAccessibleDescription('Use http or https and no user name.');
    });
  });

  it('shows the answer of a refused target change', async () => {
    const { api } = serve();
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(
        403,
        'notification-target-needs-person',
        'Only the person in the app picks the target.',
      ),
    );
    await open();
    const field = card('ntfy').getByLabelText('Topic');
    await userEvent.type(field, 'abc{Enter}');
    await waitFor(() => {
      expect(field).toHaveAccessibleDescription('Only the person in the app picks the target.');
    });
  });
});

describe('a secret', () => {
  it('is typed into a password field that does not autofill, and sent with Save', async () => {
    const { server } = serve();
    await open();
    const input = card('ntfy').getByLabelText('Access token');
    expect(input).toHaveAttribute('type', 'password');
    expect(input).toHaveAttribute('autocomplete', 'off');
    await userEvent.type(input, SECRET);
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(server.secretWrites).toEqual([{ channel: 'ntfy', value: SECRET }]);
    });
  });

  it('is never shown again: the field is empty, and Saved takes its place', async () => {
    const { server } = serve();
    const { queryClient } = await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), SECRET);
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Save' }));
    const saved = await card('ntfy').findByRole('group', { name: 'Access token' });
    expect(saved).toHaveTextContent('Saved');
    expect(screen.queryByDisplayValue(SECRET)).toBeNull();
    expect(document.body.textContent).not.toContain(SECRET);
    expect(server.state().ntfy.hasToken).toBe(true);
    // neither query nor mutation cache keeps a copy
    await waitFor(() => {
      const kept = JSON.stringify([
        queryClient
          .getQueryCache()
          .getAll()
          .map((query) => query.state.data),
        queryClient
          .getMutationCache()
          .getAll()
          .map((mutation) => mutation.state),
      ]);
      expect(kept).not.toContain(SECRET);
    });
  });

  it('is cleared from the field even when the daemon refuses it', async () => {
    const { api } = serve();
    api.set(NTFY_SECRET, () =>
      problem(422, 'notification-secret-invalid', 'The token has the wrong format.', [
        { field: 'value', message: 'Use 1 to 200 characters without spaces.' },
      ]),
    );
    const { queryClient } = await open();
    const input = card('ntfy').getByLabelText('Access token');
    await userEvent.type(input, SECRET);
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(input).toHaveAccessibleDescription(/Use 1 to 200 characters without spaces\./);
    });
    expect(input).toHaveValue('');
    expect(input).toBeInvalid();
    expect(document.body.textContent).not.toContain(SECRET);
    const kept = JSON.stringify(
      queryClient
        .getMutationCache()
        .getAll()
        .map((item) => item.state),
    );
    expect(kept).not.toContain(SECRET);
  });

  it('shows Saved with Replace and Remove when one is stored, and no input', async () => {
    serve(WITH_TOKEN);
    await open();
    const group = await card('ntfy').findByRole('group', { name: 'Access token' });
    expect(group).toHaveTextContent('Saved');
    expect(within(group).getByRole('button', { name: 'Replace' })).toBeVisible();
    expect(within(group).getByRole('button', { name: 'Remove' })).toBeVisible();
    expect(card('ntfy').queryByLabelText('Access token', { selector: 'input' })).toBeNull();
    expect(screen.queryByDisplayValue(SECRET)).toBeNull();
  });

  it('is replaced through a password field with Save and Cancel', async () => {
    const { server } = serve(WITH_TOKEN);
    await open();
    await userEvent.click(await card('ntfy').findByRole('button', { name: 'Replace' }));
    const input = card('ntfy').getByLabelText('Access token');
    expect(input).toHaveFocus();
    await userEvent.type(input, `${SECRET}{Enter}`);
    await waitFor(() => {
      expect(server.secretWrites).toEqual([{ channel: 'ntfy', value: SECRET }]);
    });
    expect(await card('ntfy').findByRole('button', { name: 'Replace' })).toHaveFocus();
    expect(screen.queryByDisplayValue(SECRET)).toBeNull();
  });

  it('is kept when Replace is cancelled, with the focus back on Replace', async () => {
    const { server } = serve(WITH_TOKEN);
    await open();
    await userEvent.click(await card('ntfy').findByRole('button', { name: 'Replace' }));
    await userEvent.type(card('ntfy').getByLabelText('Access token'), 'half');
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Cancel' }));
    expect(card('ntfy').getByRole('button', { name: 'Replace' })).toHaveFocus();
    expect(server.secretWrites).toEqual([]);
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Replace' }));
    expect(card('ntfy').getByLabelText('Access token')).toHaveValue('');
  });

  it('is removed with DELETE only after the question is answered', async () => {
    const { server } = serve(WITH_TOKEN);
    await open();
    await userEvent.click(await card('ntfy').findByRole('button', { name: 'Remove' }));
    const group = card('ntfy').getByRole('group', { name: 'Access token' });
    expect(group).toHaveTextContent('Remove the access token?');
    expect(server.secretClears).toEqual([]);
    await userEvent.click(within(group).getByRole('button', { name: 'Remove' }));
    await waitFor(() => {
      expect(server.secretClears).toEqual(['ntfy']);
    });
    expect(await card('ntfy').findByLabelText('Access token')).toHaveFocus();
  });

  it('is not removed when the question is answered with Keep', async () => {
    const { server } = serve(WITH_TOKEN);
    await open();
    await userEvent.click(await card('ntfy').findByRole('button', { name: 'Remove' }));
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Keep' }));
    expect(server.secretClears).toEqual([]);
    expect(card('ntfy').getByRole('button', { name: 'Remove' })).toHaveFocus();
  });

  it('works for the Telegram bot token and the Discord webhook as well', async () => {
    const { server } = serve();
    await open();
    await userEvent.type(card('Telegram').getByLabelText('Bot token'), '123456:made-up{Enter}');
    await userEvent.type(
      card('Discord').getByLabelText('Webhook URL'),
      'https://made.up/hook{Enter}',
    );
    await waitFor(() => {
      expect(server.secretWrites).toEqual([
        { channel: 'telegram', value: '123456:made-up' },
        { channel: 'discord', value: 'https://made.up/hook' },
      ]);
    });
  });

  it('is not sent empty', async () => {
    const { server } = serve();
    await open();
    expect(card('ntfy').getByRole('button', { name: 'Save' })).toBeDisabled();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), '   {Enter}');
    expect(server.secretWrites).toEqual([]);
  });
});

describe('a secret that needs a confirmed session', () => {
  it('shows the confirmation hint and the code field, not the daemon text', async () => {
    serve(
      {},
      { refuseSecret: () => problem(403, 'step-up-required', 'confirm this change first') },
    );
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    expect(await card('ntfy').findByLabelText('Confirmation code')).toBeVisible();
    expect(card('ntfy').getByText(/Run nullradix confirm in a terminal/)).toBeVisible();
    expect(card('ntfy').getByText(/It is saved as soon as you confirm/)).toBeVisible();
    expect(screen.queryByText('confirm this change first')).toBeNull();
  });

  it('saves again with the same value after the code is confirmed, and leaves the field empty', async () => {
    const confirm = confirmable();
    const { server, api } = serve({}, { refuseSecret: confirm.refuse }, confirm.routes);
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), SECRET);
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Save' }));
    await card('ntfy').findByLabelText('Confirmation code');
    expect(server.secretWrites).toEqual([]);
    await confirmWithCode(card('ntfy'));
    await waitFor(() => {
      expect(server.secretWrites).toEqual([{ channel: 'ntfy', value: SECRET }]);
    });
    expect(api.requests(NTFY_SECRET)).toHaveLength(2);
    expect(await card('ntfy').findByRole('group', { name: 'Access token' })).toHaveTextContent(
      'Saved',
    );
    expect(card('ntfy').queryByLabelText('Confirmation code')).toBeNull();
    expect(screen.queryByDisplayValue(SECRET)).toBeNull();
  });

  it('tries only once more, then says what the daemon still wants', async () => {
    const confirm = confirmable();
    const { api } = serve(
      {},
      { refuseSecret: () => problem(403, 'step-up-required', 'no') },
      confirm.routes,
    );
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    await card('ntfy').findByLabelText('Confirmation code');
    await confirmWithCode(card('ntfy'));
    await waitFor(() => {
      expect(api.requests(NTFY_SECRET)).toHaveLength(2);
    });
    await waitFor(() => {
      expect(card('ntfy').queryByLabelText('Confirmation code')).toBeNull();
    });
    expect(card('ntfy').getByRole('alert')).toHaveTextContent(/Run nullradix confirm/);
    expect(api.requests(NTFY_SECRET)).toHaveLength(2);
  });

  it('forgets the value when the person cancels', async () => {
    const confirm = confirmable();
    const { server, api } = serve({}, { refuseSecret: confirm.refuse }, confirm.routes);
    const { queryClient } = await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    await card('ntfy').findByLabelText('Confirmation code');
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Cancel' }));
    expect(card('ntfy').queryByLabelText('Confirmation code')).toBeNull();
    // the session is confirmed some other way, such as the link of nullradix confirm
    confirm.routes['POST /api/v1/auth/step-up']();
    await queryClient.invalidateQueries({ queryKey: sessionKeys.all });
    expect(api.requests(NTFY_SECRET)).toHaveLength(1);
    expect(server.secretWrites).toEqual([]);
  });

  it('removes after the confirmation as well', async () => {
    const confirm = confirmable();
    const { server } = serve(WITH_TOKEN, { refuseSecret: confirm.refuse }, confirm.routes);
    await open();
    await userEvent.click(await card('ntfy').findByRole('button', { name: 'Remove' }));
    await userEvent.click(
      within(card('ntfy').getByRole('group', { name: 'Access token' })).getByRole('button', {
        name: 'Remove',
      }),
    );
    await card('ntfy').findByLabelText('Confirmation code');
    expect(card('ntfy').getByText(/It is removed as soon as you confirm/)).toBeVisible();
    await confirmWithCode(card('ntfy'));
    await waitFor(() => {
      expect(server.secretClears).toEqual(['ntfy']);
    });
  });

  it('shows the detail when only the person in the app may do it', async () => {
    serve(
      {},
      {
        refuseSecret: () =>
          problem(
            403,
            'command-change-needs-person',
            'Only the person in the app can set a secret.',
          ),
      },
    );
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    const input = card('ntfy').getByLabelText('Access token');
    await waitFor(() => {
      expect(input).toHaveAccessibleDescription(/Only the person in the app can set a secret\./);
    });
    expect(card('ntfy').queryByLabelText('Confirmation code')).toBeNull();
    expect(input).toHaveValue('');
  });

  it('shows the detail of a removal that only the person may do', async () => {
    const { api } = serve(WITH_TOKEN);
    api.set(NTFY_CLEAR, () =>
      problem(
        403,
        'command-change-needs-person',
        'Only the person in the app can remove a secret.',
      ),
    );
    await open();
    await userEvent.click(await card('ntfy').findByRole('button', { name: 'Remove' }));
    await userEvent.click(
      within(card('ntfy').getByRole('group', { name: 'Access token' })).getByRole('button', {
        name: 'Remove',
      }),
    );
    expect(await card('ntfy').findByRole('alert')).toHaveTextContent(
      'Only the person in the app can remove a secret.',
    );
  });

  it('says so when the secret store does not answer', async () => {
    serve({}, { refuseSecret: () => problem(503, 'secret-store-failed', 'keychain: locked') });
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    expect(await card('ntfy').findByRole('alert')).toHaveTextContent(
      'The system secret store did not answer. Try again in a moment.',
    );
    expect(card('ntfy').getByRole('alert')).not.toHaveTextContent('keychain');
  });
});

describe('the Telegram chat', () => {
  const CHAT_LIST: TelegramChat[] = [
    { id: '42', title: 'Ada' },
    { id: '-1001234567890', title: 'Team room' },
  ];

  it('is typed and saved when the field is left', async () => {
    const { server } = serve();
    await open();
    await userEvent.type(card('Telegram').getByLabelText('Chat id'), '-100555{Enter}');
    await waitFor(() => {
      expect(server.patches).toEqual([{ telegram: { chatId: '-100555' } }]);
    });
  });

  it('is found: the chats are listed and a pick fills the chat id and saves it', async () => {
    const { server } = serve(WITH_BOT_TOKEN, { chats: CHAT_LIST });
    await open();
    await userEvent.click(card('Telegram').getByRole('button', { name: 'Find chat' }));
    const list = await card('Telegram').findByRole('group', { name: 'Chats the bot saw' });
    expect(within(list).getAllByRole('button', { name: /^(Ada|Team room)/ })).toHaveLength(2);
    await userEvent.click(within(list).getByRole('button', { name: /Team room/ }));
    expect(card('Telegram').getByLabelText('Chat id')).toHaveValue('-1001234567890');
    await waitFor(() => {
      expect(server.patches).toEqual([{ telegram: { chatId: '-1001234567890' } }]);
    });
    expect(card('Telegram').queryByRole('group', { name: 'Chats the bot saw' })).toBeNull();
    expect(card('Telegram').getByRole('button', { name: 'Find chat' })).toHaveFocus();
  });

  it('explains how the list works: the hint at the field and the help in the list', async () => {
    serve(WITH_BOT_TOKEN, { chats: CHAT_LIST });
    await open();
    expect(card('Telegram').getByLabelText('Chat id')).toHaveAccessibleDescription(
      'Send any message to your bot first, then choose Find chat.',
    );
    await userEvent.click(card('Telegram').getByRole('button', { name: 'Find chat' }));
    expect(
      await card('Telegram').findByText(
        'Telegram keeps updates for 24 h, so a chat must have written to the bot recently to be listed; otherwise enter the chat id by hand.',
      ),
    ).toBeVisible();
  });

  it('says so when no chat wrote to the bot lately', async () => {
    serve(WITH_BOT_TOKEN, { chats: [] });
    await open();
    await userEvent.click(card('Telegram').getByRole('button', { name: 'Find chat' }));
    expect(await card('Telegram').findByText(/No chat found/)).toBeVisible();
  });

  it('shows the answer when no bot token is stored', async () => {
    const { api } = serve(WITH_BOT_TOKEN);
    api.set(CHATS, () =>
      problem(409, 'notification-channel-not-ready', 'No bot token is stored for Telegram.'),
    );
    await open();
    await userEvent.click(card('Telegram').getByRole('button', { name: 'Find chat' }));
    expect(await card('Telegram').findByRole('alert')).toHaveTextContent(
      'No bot token is stored for Telegram.',
    );
  });

  it('shows what Telegram answered when it refused', async () => {
    const { api } = serve(WITH_BOT_TOKEN);
    api.set(CHATS, () =>
      problem(502, 'notification-failed', 'Telegram refused the bot token (401 Unauthorized).'),
    );
    await open();
    await userEvent.click(card('Telegram').getByRole('button', { name: 'Find chat' }));
    expect(await card('Telegram').findByRole('alert')).toHaveTextContent(
      'Telegram refused the bot token (401 Unauthorized).',
    );
  });

  it('is closed with its button', async () => {
    serve(WITH_BOT_TOKEN, { chats: CHAT_LIST });
    await open();
    await userEvent.click(card('Telegram').getByRole('button', { name: 'Find chat' }));
    await card('Telegram').findByRole('group', { name: 'Chats the bot saw' });
    await userEvent.click(card('Telegram').getByRole('button', { name: 'Close' }));
    expect(card('Telegram').queryByRole('group', { name: 'Chats the bot saw' })).toBeNull();
  });

  it('shows what the daemon refused at the field', async () => {
    const { api } = serve();
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(422, 'settings-invalid', 'the settings are not valid', [
        { field: 'telegram.chatId', message: 'A chat id is a number.' },
      ]),
    );
    await open();
    const field = card('Telegram').getByLabelText('Chat id');
    await userEvent.type(field, 'abc{Enter}');
    await waitFor(() => {
      expect(field).toHaveAccessibleDescription(/A chat id is a number\./);
    });
  });
});

describe('the Find chat button', () => {
  it('waits for the bot token and says why', async () => {
    serve();
    await open();
    const button = card('Telegram').getByRole('button', { name: 'Find chat' });
    expect(button).toBeDisabled();
    expect(button).toHaveAccessibleDescription(/Find chat needs the bot token, so save it first\./);
  });

  it('works once a bot token is stored', async () => {
    serve(WITH_BOT_TOKEN);
    await open();
    const button = card('Telegram').getByRole('button', { name: 'Find chat' });
    expect(button).toBeEnabled();
    expect(button).not.toHaveAccessibleDescription(/save it first/);
  });
});

describe('where the focus goes after a secret is refused', () => {
  it('moves to the confirmation code, which is announced as a status', async () => {
    serve(
      {},
      { refuseSecret: () => problem(403, 'step-up-required', 'confirm this change first') },
    );
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    expect(await card('ntfy').findByLabelText('Confirmation code')).toHaveFocus();
    expect(card('ntfy').getByText(/It is saved as soon as you confirm/)).toHaveAttribute(
      'role',
      'status',
    );
  });

  it.each([
    [
      'a refused value',
      () =>
        problem(422, 'notification-secret-invalid', 'Not valid.', [
          { field: 'value', message: 'Not valid.' },
        ]),
    ],
    [
      'a change only the person may make',
      () => problem(403, 'command-change-needs-person', 'Only the person may.'),
    ],
    ['a secret store that does not answer', () => problem(503, 'secret-store-failed', 'locked')],
  ])('returns to the secret field after %s', async (_name, refusal) => {
    serve({}, { refuseSecret: refusal });
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    await card('ntfy').findByRole('alert');
    await waitFor(() => {
      expect(card('ntfy').getByLabelText('Access token')).toHaveFocus();
    });
  });

  it('returns to the Remove button after a refused removal', async () => {
    const { api } = serve(WITH_TOKEN);
    api.set(NTFY_CLEAR, () => problem(403, 'command-change-needs-person', 'Only the person may.'));
    await open();
    await userEvent.click(await card('ntfy').findByRole('button', { name: 'Remove' }));
    await userEvent.click(
      within(card('ntfy').getByRole('group', { name: 'Access token' })).getByRole('button', {
        name: 'Remove',
      }),
    );
    await card('ntfy').findByRole('alert');
    await waitFor(() => {
      expect(card('ntfy').getByRole('button', { name: 'Remove' })).toHaveFocus();
    });
  });
});

describe('the order of saves', () => {
  it('sends a secret after the settings change that was made before it', async () => {
    const order: string[] = [];
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const { api, server } = serve(
      {},
      {
        refuseSecret: () => {
          order.push('secret');
          return null;
        },
      },
    );
    const real = api.get('PATCH /api/v1/settings/notifications');
    api.set('PATCH /api/v1/settings/notifications', async (request) => {
      await gate;
      order.push('settings');
      return real ? real(request) : problem(500, 'internal', 'no handler');
    });
    await open();
    await userEvent.type(card('ntfy').getByLabelText('Topic'), 'my-topic{Enter}');
    await waitFor(() => {
      expect(api.requests('PATCH /api/v1/settings/notifications')).toHaveLength(1);
    });
    await userEvent.type(card('ntfy').getByLabelText('Access token'), `${SECRET}{Enter}`);
    release();
    await waitFor(() => {
      expect(server.secretWrites).toHaveLength(1);
    });
    expect(order).toEqual(['settings', 'secret']);
  });
});

describe('a save that was dropped', () => {
  function failFirstSave(api: ReturnType<typeof serve>['api']) {
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const real = api.get('PATCH /api/v1/settings/notifications');
    let first = true;
    api.set('PATCH /api/v1/settings/notifications', async (request) => {
      if (first) {
        first = false;
        await gate;
        return problem(500, 'internal', 'the database is locked');
      }
      return real ? real(request) : problem(500, 'internal', 'no handler');
    });
    return release;
  }

  it('says an earlier change failed, in a card', async () => {
    const { api } = serve();
    const release = failFirstSave(api);
    await open();
    await userEvent.click(card('ntfy').getByRole('switch', { name: 'Enabled ntfy' }));
    await waitFor(() => {
      expect(api.requests('PATCH /api/v1/settings/notifications')).toHaveLength(1);
    });
    const group = card('ntfy').getByRole('group', { name: 'Events for ntfy' });
    await userEvent.click(within(group).getByRole('checkbox', { name: 'Merged' }));
    release();
    expect(
      await card('ntfy').findByText('An earlier change failed, so this one was not sent.'),
    ).toBeVisible();
    expect(api.requests('PATCH /api/v1/settings/notifications')).toHaveLength(1);
  });

  it('says it in the delivery panel as well', async () => {
    const { api } = serve();
    const release = failFirstSave(api);
    await open();
    await userEvent.click(screen.getByRole('switch', { name: 'Quiet hours' }));
    await waitFor(() => {
      expect(api.requests('PATCH /api/v1/settings/notifications')).toHaveLength(1);
    });
    const image = screen.getByRole('switch', { name: 'Large image when a session waits' });
    await userEvent.click(image);
    release();
    await waitFor(() => {
      expect(image).toHaveAccessibleDescription(
        /An earlier change failed, so this one was not sent\./,
      );
    });
  });
});

describe('the events of a card', () => {
  it.each([
    ['ntfy', 'ntfy', NOTIFICATION_EVENTS.filter((event) => event !== 'merged')],
    [
      'Telegram',
      'telegram',
      ['question', 'research', 'review', 'blocked', 'merge-waiting', 'merged', 'budget'],
    ],
    [
      'Discord',
      'discord',
      ['question', 'research', 'review', 'blocked', 'merge-waiting', 'merged', 'budget'],
    ],
  ] as const)('%s saves its own list when Merged is clicked', async (name, key, expected) => {
    const { server } = serve();
    await open();
    const group = card(name).getByRole('group', { name: `Events for ${name}` });
    await userEvent.click(within(group).getByRole('checkbox', { name: 'Merged' }));
    await waitFor(() => {
      expect(server.patches).toEqual([{ [key]: { events: expected } }]);
    });
    expect(server.state().events).toEqual([...NOTIFICATION_EVENTS]);
  });

  it('removes an event from the list of that channel only', async () => {
    const { server } = serve();
    await open();
    const group = card('Telegram').getByRole('group', { name: 'Events for Telegram' });
    await userEvent.click(within(group).getByRole('checkbox', { name: 'New question' }));
    await waitFor(() => {
      expect(server.patches).toEqual([
        { telegram: { events: ['research', 'review', 'blocked', 'merge-waiting', 'budget'] } },
      ]);
    });
    expect(server.state().ntfy.events).toEqual([...NOTIFICATION_EVENTS]);
  });

  it('shows a refusal under the list and puts the box back', async () => {
    const { api } = serve();
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(422, 'settings-invalid', 'The events are not valid.'),
    );
    await open();
    const group = card('Discord').getByRole('group', { name: 'Events for Discord' });
    await userEvent.click(within(group).getByRole('checkbox', { name: 'Merged' }));
    expect(await card('Discord').findByRole('alert')).toHaveTextContent(
      'The events are not valid.',
    );
    await waitFor(() => {
      expect(within(group).getByRole('checkbox', { name: 'Merged' })).not.toBeChecked();
    });
  });
});

describe('the test message', () => {
  it('cannot be sent while the channel is not set up', async () => {
    serve();
    await open();
    for (const name of ['ntfy', 'Telegram', 'Discord'] as const) {
      expect(card(name).getByRole('button', { name: `Send a test to ${name}` })).toBeDisabled();
    }
  });

  it('is sent to its own channel once the channel is ready', async () => {
    const { server } = serve({
      discord: {
        enabled: true,
        events: ['question'],
        hasWebhook: true,
        ready: true,
      },
    });
    await open();
    expect(card('ntfy').getByRole('button', { name: 'Send a test to ntfy' })).toBeDisabled();
    await userEvent.click(card('Discord').getByRole('button', { name: 'Send a test to Discord' }));
    expect(await card('Discord').findByText('Test message sent to Discord.')).toBeVisible();
    expect(server.tests).toEqual([{ channel: 'discord' }]);
    expect(card('ntfy').queryByText(/Test message sent/)).toBeNull();
  });

  it('shows why the channel is not ready, in its own card', async () => {
    const { api } = serve(WITH_TOKEN);
    api.set(TEST, () =>
      problem(409, 'notification-channel-not-ready', 'The topic of ntfy is empty.'),
    );
    await open();
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Send a test to ntfy' }));
    const alert = await card('ntfy').findByRole('alert');
    expect(alert).toHaveTextContent('This channel is not ready');
    expect(alert).toHaveTextContent('The topic of ntfy is empty.');
    expect(card('Telegram').queryByRole('alert')).toBeNull();
  });

  it('shows the answer of a channel that refused the message', async () => {
    const { api } = serve(WITH_TOKEN);
    api.set(TEST, () => problem(502, 'notification-failed', 'ntfy answered 401 for the [secret].'));
    await open();
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Send a test to ntfy' }));
    const alert = await card('ntfy').findByRole('alert');
    expect(alert).toHaveTextContent('The notice did not arrive');
    expect(alert).toHaveTextContent('ntfy answered 401 for the [secret].');
  });

  it('keeps the detail of a server error to itself', async () => {
    const { api } = serve(WITH_TOKEN);
    api.set(TEST, () => problem(500, 'internal', 'panicked at crates/app/src/notify.rs:7'));
    await open();
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Send a test to ntfy' }));
    const alert = await card('ntfy').findByRole('alert');
    expect(alert).toHaveTextContent('Could not send the test notice');
    expect(alert).not.toHaveTextContent('panicked');
  });

  it('sends one test at a time', async () => {
    let release: (response: Response) => void = () => undefined;
    const { api } = serve(WITH_TOKEN);
    api.set(
      TEST,
      () =>
        new Promise<Response>((resolve) => {
          release = resolve;
        }),
    );
    await open();
    await userEvent.click(card('ntfy').getByRole('button', { name: 'Send a test to ntfy' }));
    await waitFor(() => {
      expect(card('ntfy').getByRole('button', { name: 'Send a test to ntfy' })).toBeDisabled();
    });
    release(new Response(null, { status: 204 }));
    await card('ntfy').findByText('Test message sent to ntfy.');
  });
});

describe('before the daemon has answered', () => {
  it('locks the fields of every card', async () => {
    fakeApi({ 'GET /api/v1/settings/notifications': () => problem(500, 'internal', 'broken') });
    renderApp('/settings#notifications');
    expect(await screen.findByText('Could not load the notification settings.')).toBeVisible();
    expect(card('ntfy').getByLabelText('Server')).toBeDisabled();
    expect(card('ntfy').getByLabelText('Access token')).toBeDisabled();
    expect(card('Telegram').getByRole('button', { name: 'Find chat' })).toBeDisabled();
    expect(card('Discord').getByRole('switch', { name: 'Enabled Discord' })).toBeDisabled();
  });
});
