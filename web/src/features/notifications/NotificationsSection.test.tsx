import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fakeApi, problem } from '../../test/fakeApi';
import { notificationServer } from '../../test/notificationServer';
import { renderApp } from '../../test/renderApp';
import { SECTIONS, sectionMatches } from '../settings/sections';
import { NOTIFICATION_EVENTS, type NotificationSettings } from './queries';

function serve(seed: Partial<NotificationSettings> = {}, more: Parameters<typeof fakeApi>[0] = {}) {
  const server = notificationServer({ saved: true, ...seed });
  const api = fakeApi({ ...server.routes, ...more });
  return { server, api };
}

// A browser with the Notification API; asking answers with `answer`.
function stubNotice(
  permission: NotificationPermission,
  answer: NotificationPermission = permission,
) {
  const notice = {
    permission,
    requestPermission: vi.fn(() => {
      notice.permission = answer;
      return Promise.resolve(answer);
    }),
  };
  vi.stubGlobal('Notification', notice);
  return notice.requestPermission;
}

function inShell() {
  Reflect.set(window, '__TAURI_INTERNALS__', { invoke: () => Promise.resolve(null) });
}

afterEach(() => {
  Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
});

async function open() {
  renderApp('/settings#notifications');
  await waitFor(() => {
    expect(screen.getByRole('switch', { name: 'Quiet hours' })).toBeEnabled();
  });
}

function card(name: string) {
  return screen.getByRole('radio', { name });
}

// An event of the Desktop and Browser notices; the channel cards have their own.
function box(name: string) {
  return within(screen.getByRole('region', { name: 'Events' })).getByRole('checkbox', { name });
}

// A time typed into a field and left, which is when it is saved.
function setTime(input: HTMLElement, value: string) {
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

function start() {
  return screen.getByLabelText('Starts at');
}

function end() {
  return screen.getByLabelText('Ends at');
}

describe('the delivery', () => {
  it('shows what the daemon keeps', async () => {
    stubNotice('granted');
    serve({ delivery: 'browser', heroImage: true });
    await open();
    expect(card('Browser')).toBeChecked();
    expect(card('Desktop')).not.toBeChecked();
    expect(card('Off')).not.toBeChecked();
  });

  it('describes each choice in one line', async () => {
    stubNotice('granted');
    serve();
    await open();
    expect(card('Desktop')).toHaveAccessibleDescription(
      'A system notice, also while the window is hidden.',
    );
    expect(card('Browser')).toHaveAccessibleDescription(
      'A browser notice while a NULLRADIX tab is open.',
    );
  });

  it('saves Desktop at once', async () => {
    const { server } = serve({ delivery: 'off' });
    await open();
    await userEvent.click(card('Desktop'));
    expect(card('Desktop')).toBeChecked();
    await waitFor(() => {
      expect(server.state().delivery).toBe('desktop');
    });
    expect(server.patches).toEqual([{ delivery: 'desktop' }]);
  });

  it('saves Off at once', async () => {
    const { server } = serve({ delivery: 'desktop' });
    await open();
    await userEvent.click(card('Off'));
    await waitFor(() => {
      expect(server.patches).toEqual([{ delivery: 'off' }]);
    });
  });

  it('asks for the permission only when Browser is chosen, then saves it', async () => {
    const request = stubNotice('default', 'granted');
    const { server } = serve({ delivery: 'desktop' });
    await open();
    expect(request).not.toHaveBeenCalled();
    await userEvent.click(card('Browser'));
    await waitFor(() => {
      expect(server.patches).toEqual([{ delivery: 'browser' }]);
    });
    expect(request).toHaveBeenCalledTimes(1);
    expect(card('Browser')).toBeChecked();
  });

  it('does not ask again when the permission is already given', async () => {
    const request = stubNotice('granted');
    const { server } = serve({ delivery: 'desktop' });
    await open();
    await userEvent.click(card('Browser'));
    await waitFor(() => {
      expect(server.patches).toEqual([{ delivery: 'browser' }]);
    });
    expect(request).not.toHaveBeenCalled();
  });

  it('saves nothing and says so when the permission is denied', async () => {
    const request = stubNotice('default', 'denied');
    const { server } = serve({ delivery: 'desktop' });
    await open();
    await userEvent.click(card('Browser'));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Browser notices were not allowed');
    expect(alert).toHaveTextContent('nothing was saved');
    expect(request).toHaveBeenCalledTimes(1);
    expect(card('Desktop')).toBeChecked();
    expect(server.patches).toEqual([]);
  });

  it('drops the old complaint when the next choice goes through', async () => {
    const request = stubNotice('default', 'denied');
    const { api } = serve({ delivery: 'off' });
    const route = 'PATCH /api/v1/settings/notifications';
    const accept = api.get(route);
    let refuse = true;
    api.set(route, (patch) =>
      refuse
        ? problem(403, 'decision-needs-person', 'an agent may not change notifications')
        : (accept?.(patch) ?? problem(404, 'not-found', route)),
    );
    await open();
    await userEvent.click(card('Browser'));
    await screen.findByText('Browser notices were not allowed');
    await userEvent.click(card('Desktop'));
    await screen.findByText('Could not change the delivery');
    expect(screen.queryByText('Browser notices were not allowed')).toBeNull();
    refuse = false;
    await userEvent.click(card('Desktop'));
    await waitFor(() => {
      expect(screen.queryByText('Could not change the delivery')).toBeNull();
    });
    expect(request).toHaveBeenCalledTimes(1);
  });

  it('treats a refusal of the question as a denial', async () => {
    const request = stubNotice('default');
    request.mockRejectedValue(new TypeError('not allowed here'));
    const { server } = serve({ delivery: 'desktop' });
    await open();
    await userEvent.click(card('Browser'));
    expect(await screen.findByRole('alert')).toHaveTextContent('were not allowed');
    expect(server.patches).toEqual([]);
  });

  it('shows Browser disabled when the browser has no notices', async () => {
    serve({ delivery: 'desktop' });
    await open();
    expect(card('Browser')).toBeDisabled();
    expect(card('Browser')).toHaveAccessibleDescription('This browser cannot show notices.');
    expect(card('Desktop')).toBeEnabled();
  });

  it('offers to allow notices when Browser is saved but not allowed here', async () => {
    const request = stubNotice('default', 'granted');
    serve({ delivery: 'browser' });
    await open();
    const alert = screen.getByText('This browser has not allowed notices yet').closest('.alert');
    if (!(alert instanceof HTMLElement)) throw new Error('the alert is missing');
    await userEvent.click(within(alert).getByRole('button', { name: 'Allow notices' }));
    expect(request).toHaveBeenCalledTimes(1);
    await waitFor(() => {
      expect(screen.queryByText('This browser has not allowed notices yet')).toBeNull();
    });
  });

  it('says when this browser blocks notices for good', async () => {
    stubNotice('denied');
    serve({ delivery: 'browser' });
    await open();
    expect(screen.getByText('This browser blocks notices')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Allow notices' })).toBeNull();
  });

  it('puts the card back and says why when the daemon refuses', async () => {
    const { server, api } = serve({ delivery: 'off' });
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(403, 'decision-needs-person', 'an agent may not change notifications'),
    );
    await open();
    await userEvent.click(card('Desktop'));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Could not change the delivery');
    expect(alert).toHaveTextContent('an agent may not change notifications');
    await waitFor(() => {
      expect(card('Off')).toBeChecked();
    });
    expect(server.state().delivery).toBe('off');
  });

  it('shows a switch instead of the cards inside the desktop shell', async () => {
    inShell();
    const { server } = serve({ delivery: 'desktop' });
    await open();
    expect(screen.queryByRole('radio')).toBeNull();
    const switchBox = screen.getByRole('switch', { name: 'Show notifications' });
    expect(switchBox).toBeChecked();
    await userEvent.click(switchBox);
    await waitFor(() => {
      expect(server.patches).toEqual([{ delivery: 'off' }]);
    });
    expect(switchBox).not.toBeChecked();
    await userEvent.click(switchBox);
    await waitFor(() => {
      expect(server.patches).toEqual([{ delivery: 'off' }, { delivery: 'desktop' }]);
    });
  });

  it('shows the switch on inside the desktop shell when the delivery is browser tabs', async () => {
    inShell();
    const { server } = serve({ delivery: 'browser' });
    await open();
    const switchBox = screen.getByRole('switch', { name: 'Show notifications' });
    expect(switchBox).toBeChecked();
    expect(switchBox).toHaveAccessibleDescription(/browser tabs, not in this app/);
    await userEvent.click(switchBox);
    await waitFor(() => {
      expect(server.patches).toEqual([{ delivery: 'off' }]);
    });
  });

  it('never asks for the permission inside the desktop shell', async () => {
    inShell();
    const request = stubNotice('default', 'granted');
    serve({ delivery: 'off' });
    await open();
    await userEvent.click(screen.getByRole('switch', { name: 'Show notifications' }));
    expect(request).not.toHaveBeenCalled();
    expect(screen.queryByText('This browser has not allowed notices yet')).toBeNull();
  });
});

describe('the large image', () => {
  it('shows with Desktop and saves at once', async () => {
    const { server } = serve({ delivery: 'desktop' });
    await open();
    const image = screen.getByRole('switch', { name: 'Large image when a session waits' });
    expect(image).toHaveAccessibleDescription('Windows only');
    await userEvent.click(image);
    await waitFor(() => {
      expect(server.patches).toEqual([{ heroImage: true }]);
    });
  });

  it.each(['off', 'browser'] as const)('is not offered with the delivery %s', async (delivery) => {
    stubNotice('granted');
    serve({ delivery });
    await open();
    expect(screen.queryByRole('switch', { name: 'Large image when a session waits' })).toBeNull();
  });

  it('shows the refusal at its row and puts the switch back', async () => {
    const { api } = serve({ delivery: 'desktop' });
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(500, 'internal', 'the database is locked'),
    );
    await open();
    const image = screen.getByRole('switch', { name: 'Large image when a session waits' });
    await userEvent.click(image);
    await waitFor(() => {
      expect(image).toHaveAccessibleDescription(/Could not save the setting\./);
    });
    expect(image).not.toBeChecked();
  });
});

describe('the events', () => {
  it('lists the ten events in the order of the settings', async () => {
    serve();
    await open();
    const group = screen.getByRole('group', { name: 'Show a notice for' });
    expect(
      within(group)
        .getAllByRole('checkbox')
        .map((item) => item.getAttribute('aria-label') ?? item.closest('label')?.textContent),
    ).toEqual([
      'Session needs an answer',
      'Session is done',
      'New question',
      'Research is in',
      'Ready for review',
      'Blocked or stuck',
      'Merge waiting',
      'Merged',
      'Dispatcher paused',
      'Budget',
    ]);
  });

  it('shows which events are on', async () => {
    serve({ events: ['question', 'budget'] });
    await open();
    expect(box('New question')).toBeChecked();
    expect(box('Budget')).toBeChecked();
    expect(box('Merged')).not.toBeChecked();
  });

  it('sends the list without an event that is unticked', async () => {
    const { server } = serve();
    await open();
    await userEvent.click(box('Merged'));
    expect(box('Merged')).not.toBeChecked();
    await waitFor(() => {
      expect(server.patches).toHaveLength(1);
    });
    expect(server.patches[0]).toEqual({
      events: NOTIFICATION_EVENTS.filter((event) => event !== 'merged'),
    });
  });

  it('adds a ticked event back in the order of the settings', async () => {
    const { server } = serve({ events: ['budget', 'review'] });
    await open();
    await userEvent.click(box('New question'));
    await waitFor(() => {
      expect(server.patches).toEqual([{ events: ['question', 'review', 'budget'] }]);
    });
  });

  it('builds a second change on the first one', async () => {
    const { server } = serve();
    await open();
    await userEvent.click(box('Merged'));
    await userEvent.click(box('Budget'));
    await waitFor(() => {
      expect(server.patches).toHaveLength(2);
    });
    expect(server.patches[1]).toEqual({
      events: NOTIFICATION_EVENTS.filter((event) => event !== 'merged' && event !== 'budget'),
    });
  });

  it('drops a change queued behind a refused one instead of saving the refused one', async () => {
    const { server, api } = serve();
    const route = 'PATCH /api/v1/settings/notifications';
    let refuse: (response: Response) => void = () => undefined;
    api.set(
      route,
      () =>
        new Promise<Response>((resolve) => {
          refuse = resolve;
        }),
    );
    await open();
    await userEvent.click(box('Merged'));
    // built on the list without Merged, while the first save is still running
    await userEvent.click(box('Budget'));
    expect(api.requests(route)).toHaveLength(1);
    refuse(problem(500, 'internal', 'the database is locked'));
    await waitFor(() => {
      expect(box('Merged')).toBeChecked();
    });
    await waitFor(() => {
      expect(box('Budget')).toBeChecked();
    });
    // nothing but the refused request ever went out, and the screen matches the daemon
    expect(api.requests(route)).toHaveLength(1);
    expect(server.state().events).toEqual(NOTIFICATION_EVENTS);
    expect(box('Merged')).toBeChecked();
    expect(screen.getAllByRole('alert').length).toBeGreaterThan(0);
  });

  it('saves a later change normally after a refused one', async () => {
    const { server, api } = serve();
    const route = 'PATCH /api/v1/settings/notifications';
    const accept = api.get(route);
    let refuse = true;
    api.set(route, (request) =>
      refuse
        ? problem(500, 'internal', 'the database is locked')
        : (accept?.(request) ?? problem(404, 'not-found', route)),
    );
    await open();
    await userEvent.click(box('Merged'));
    await waitFor(() => {
      expect(box('Merged')).toBeChecked();
    });
    refuse = false;
    await userEvent.click(box('Budget'));
    await waitFor(() => {
      expect(server.patches).toEqual([
        { events: NOTIFICATION_EVENTS.filter((event) => event !== 'budget') },
      ]);
    });
  });

  it('puts the box back and says why when the daemon refuses', async () => {
    const { api } = serve();
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(422, 'settings-invalid', 'the events are not valid', [
        { field: 'events', message: 'unknown event' },
      ]),
    );
    await open();
    await userEvent.click(box('Merged'));
    const panel = screen.getByRole('region', { name: 'Events' });
    const alert = await within(panel).findByRole('alert');
    expect(alert).toHaveTextContent('the events are not valid');
    await waitFor(() => {
      expect(box('Merged')).toBeChecked();
    });
  });

  it('is locked while the delivery is off', async () => {
    serve({ delivery: 'off' });
    await open();
    expect(box('Merged')).toBeDisabled();
    expect(screen.getByText(/Delivery is off/)).toBeVisible();
  });
});

describe('the quiet hours', () => {
  it('shows the stored window', async () => {
    serve({ quietHours: { enabled: true, from: '23:15', to: '06:30' } });
    await open();
    expect(screen.getByRole('switch', { name: 'Quiet hours' })).toBeChecked();
    expect(start()).toHaveValue('23:15');
    expect(end()).toHaveValue('06:30');
  });

  it('names the channels they apply to', async () => {
    serve();
    await open();
    expect(screen.getByRole('switch', { name: 'Quiet hours' })).toHaveAccessibleDescription(
      'Applies to ntfy, Telegram and Discord.',
    );
  });

  it('keeps the times locked until the switch is on, then saves it', async () => {
    const { server } = serve();
    await open();
    expect(start()).toBeDisabled();
    expect(end()).toBeDisabled();
    await userEvent.click(screen.getByRole('switch', { name: 'Quiet hours' }));
    expect(start()).toBeEnabled();
    await waitFor(() => {
      expect(server.patches).toEqual([{ quietHours: { enabled: true } }]);
    });
  });

  it('saves nothing while a time is typed, only when the field is left', async () => {
    const { server } = serve({ quietHours: { enabled: true, from: '22:00', to: '07:00' } });
    await open();
    // typing 23:15 passes 23:01 on the way
    fireEvent.change(start(), { target: { value: '23:01' } });
    fireEvent.change(start(), { target: { value: '23:15' } });
    expect(server.patches).toEqual([]);
    fireEvent.blur(start());
    await waitFor(() => {
      expect(server.patches).toEqual([{ quietHours: { from: '23:15' } }]);
    });
  });

  it('saves a typed time with Enter', async () => {
    const { server } = serve({ quietHours: { enabled: true, from: '22:00', to: '07:00' } });
    await open();
    fireEvent.change(end(), { target: { value: '08:00' } });
    await userEvent.type(end(), '{Enter}');
    await waitFor(() => {
      expect(server.patches).toEqual([{ quietHours: { to: '08:00' } }]);
    });
  });

  it('names the clock the times follow', async () => {
    serve();
    await open();
    expect(start()).toHaveAccessibleDescription(/The time of the computer that runs NULLRADIX/);
    expect(end()).toHaveAccessibleDescription(/The time of the computer that runs NULLRADIX/);
  });

  it('saves a changed start without touching the end', async () => {
    const { server } = serve({ quietHours: { enabled: true, from: '22:00', to: '07:00' } });
    await open();
    setTime(start(), '21:30');
    await waitFor(() => {
      expect(server.patches).toEqual([{ quietHours: { from: '21:30' } }]);
    });
    expect(server.state().quietHours).toEqual({ enabled: true, from: '21:30', to: '07:00' });
    setTime(end(), '08:15');
    await waitFor(() => {
      expect(server.patches[1]).toEqual({ quietHours: { to: '08:15' } });
    });
  });

  it('sends nothing while the time is not a whole HH:MM', async () => {
    const { server } = serve({ quietHours: { enabled: true, from: '22:00', to: '07:00' } });
    await open();
    setTime(start(), '');
    setTime(start(), '25:00');
    expect(server.patches).toEqual([]);
  });

  it('refuses an equal start and end without asking the daemon', async () => {
    const { server } = serve({ quietHours: { enabled: true, from: '22:00', to: '07:00' } });
    await open();
    setTime(end(), '22:00');
    expect(end()).toHaveAccessibleDescription(/must be different times/);
    expect(end()).toBeInvalid();
    expect(start()).not.toHaveAccessibleDescription(/must be different times/);
    expect(server.patches).toEqual([]);
    setTime(end(), '06:00');
    await waitFor(() => {
      expect(server.patches).toEqual([{ quietHours: { to: '06:00' } }]);
    });
    expect(end()).not.toHaveAccessibleDescription(/must be different times/);
  });

  it.each([
    ['from', 'Starts at', 'Ends at'],
    ['to', 'Ends at', 'Starts at'],
  ] as const)('shows the daemon refusal of %s at that input', async (edge, label, other) => {
    const { api } = serve({ quietHours: { enabled: true, from: '22:00', to: '07:00' } });
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(422, 'settings-invalid', 'the quiet hours are not valid', [
        { field: `quietHours.${edge}`, message: `the ${edge} time is refused` },
      ]),
    );
    await open();
    setTime(screen.getByLabelText(label), '20:00');
    await waitFor(() => {
      expect(screen.getByLabelText(label)).toHaveAccessibleDescription(
        new RegExp(`the ${edge} time is refused`),
      );
    });
    expect(screen.getByLabelText(label)).toBeInvalid();
    expect(screen.getByLabelText(other)).not.toBeInvalid();
    // the refused time is put back
    await waitFor(() => {
      expect(screen.getByLabelText(label)).toHaveValue(edge === 'from' ? '22:00' : '07:00');
    });
  });

  it('shows a refusal that names no time above the fields', async () => {
    const { api } = serve();
    api.set('PATCH /api/v1/settings/notifications', () =>
      problem(500, 'internal', 'the database is locked'),
    );
    await open();
    await userEvent.click(screen.getByRole('switch', { name: 'Quiet hours' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not save the quiet hours.');
    await waitFor(() => {
      expect(screen.getByRole('switch', { name: 'Quiet hours' })).not.toBeChecked();
    });
  });
});

describe('the test notice', () => {
  it('posts the desktop channel and says it was sent', async () => {
    const { server } = serve({ delivery: 'desktop' });
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    expect(await screen.findByText('Test notice sent.')).toBeVisible();
    expect(server.tests).toEqual([{ channel: 'desktop' }]);
  });

  it('posts the browser channel for the browser delivery and hints at the tab in front', async () => {
    stubNotice('granted');
    const { server } = serve({ delivery: 'browser' });
    await open();
    expect(screen.getByRole('button', { name: 'Send a test' })).toHaveAccessibleDescription(
      /switch to another window/,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    await screen.findByText('Test notice sent.');
    expect(server.tests).toEqual([{ channel: 'browser' }]);
  });

  it('is off with the delivery off', async () => {
    serve({ delivery: 'off' });
    await open();
    expect(screen.getByRole('button', { name: 'Send a test' })).toBeDisabled();
  });

  it('shows why the delivery is not ready', async () => {
    const { api } = serve({ delivery: 'browser' });
    stubNotice('granted');
    api.set('POST /api/v1/notifications/test', () =>
      problem(409, 'notification-channel-not-ready', 'no open tab listens'),
    );
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('This delivery is not ready');
    expect(alert).toHaveTextContent('no open tab listens');
    expect(screen.queryByText('Test notice sent.')).toBeNull();
  });

  it('shows the answer of a channel that refused the notice', async () => {
    const { api } = serve();
    api.set('POST /api/v1/notifications/test', () =>
      problem(502, 'notification-failed', 'the toast helper exited with 1'),
    );
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('The notice did not arrive');
    expect(alert).toHaveTextContent('the toast helper exited with 1');
  });

  it('shows the detail of another refusal', async () => {
    const { api } = serve();
    api.set('POST /api/v1/notifications/test', () =>
      problem(403, 'decision-needs-person', 'an agent may not send test notices'),
    );
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Could not send the test notice');
    expect(alert).toHaveTextContent('an agent may not send test notices');
  });

  it('keeps the detail of a server error to itself', async () => {
    const { api } = serve();
    api.set('POST /api/v1/notifications/test', () =>
      problem(500, 'internal', 'panicked at crates/app/src/notifications.rs:42'),
    );
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Could not send the test notice');
    expect(alert).not.toHaveTextContent('panicked');
  });

  it('says so without a detail when the daemon cannot be reached', async () => {
    const { api } = serve();
    api.set('POST /api/v1/notifications/test', () => {
      throw new TypeError('offline');
    });
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Could not send the test notice');
    expect(alert).not.toHaveTextContent('offline');
  });

  it('forgets the answer when the delivery changes', async () => {
    serve({ delivery: 'desktop' });
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    await screen.findByText('Test notice sent.');
    await userEvent.click(card('Off'));
    expect(screen.queryByText('Test notice sent.')).toBeNull();
  });

  it('sends one test at a time', async () => {
    let release: (response: Response) => void = () => undefined;
    const { api } = serve();
    api.set(
      'POST /api/v1/notifications/test',
      () =>
        new Promise<Response>((resolve) => {
          release = resolve;
        }),
    );
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Send a test' }));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Send a test' })).toBeDisabled();
    });
    release(new Response(null, { status: 204 }));
    await screen.findByText('Test notice sent.');
    expect(screen.getByRole('button', { name: 'Send a test' })).toBeEnabled();
  });
});

describe('before the daemon has answered', () => {
  it('locks every control and says when the settings cannot be read', async () => {
    fakeApi({
      'GET /api/v1/settings/notifications': () => problem(500, 'internal', 'broken'),
    });
    renderApp('/settings#notifications');
    expect(await screen.findByText('Could not load the notification settings.')).toBeVisible();
    expect(screen.getByRole('switch', { name: 'Quiet hours' })).toBeDisabled();
    expect(box('Merged')).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Send a test' })).toBeDisabled();
  });
});

describe('the keyboard', () => {
  it('moves the delivery with the arrow keys and asks from that key press', async () => {
    const request = stubNotice('default', 'granted');
    const { server } = serve({ delivery: 'desktop' });
    await open();
    card('Desktop').focus();
    await userEvent.keyboard('{ArrowRight}');
    await waitFor(() => {
      expect(server.patches).toEqual([{ delivery: 'browser' }]);
    });
    expect(request).toHaveBeenCalledTimes(1);
    expect(card('Browser')).toHaveFocus();
  });

  it('ticks an event with the space bar', async () => {
    const { server } = serve();
    await open();
    box('Merged').focus();
    await userEvent.keyboard(' ');
    await waitFor(() => {
      expect(server.patches).toHaveLength(1);
    });
  });
});

describe('the section entry', () => {
  it('sits in the app group right after Interface', () => {
    const ids = SECTIONS.map((section) => section.id);
    const at = ids.indexOf('notifications');
    expect(ids[at - 1]).toBe('interface');
    expect(SECTIONS[at]).toMatchObject({
      group: 'app',
      title: 'Notifications',
      hint: 'Desktop, browser and phone notices',
    });
  });

  it.each(['notification', 'toast', 'ntfy', 'telegram', 'discord', 'quiet', 'Budget'])(
    'is found by the word %s',
    (word) => {
      const found = SECTIONS.filter((section) => sectionMatches(section, word));
      expect(found.map((section) => section.id)).toContain('notifications');
    },
  );

  it('is the one section the filter keeps for ntfy', async () => {
    serve();
    renderApp('/settings');
    await userEvent.type(screen.getByRole('searchbox', { name: 'Filter settings' }), 'ntfy');
    const nav = screen.getByRole('navigation', { name: 'Settings sections' });
    expect(
      within(nav)
        .getAllByRole('link')
        .map((link) => link.textContent),
    ).toEqual(['Notifications']);
  });
});
