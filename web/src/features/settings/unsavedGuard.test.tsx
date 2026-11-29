import { act, createEvent, fireEvent, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { configView } from '../../test/dispatcherFixture';
import { fakeApi, json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import type { Customization } from '../customizations/queries';
import type { Snippet } from '../snippets/queries';

const ACCOUNT_ID = '0190a0b0-0000-7000-8000-000000000002';

const customization: Customization = {
  point: 'skill',
  name: 'review',
  kind: 'new',
  state: 'active',
  content: '---\ndescription: Reviews\n---\nBody',
  enabled: true,
  base: 'none',
  standard: false,
  problems: [],
  warnings: [],
  createdAt: 1,
  updatedAt: 1,
  version: 1,
};

const snippet: Snippet = {
  id: 'red',
  name: 'Red links',
  css: 'a { color: red }',
  enabled: true,
  order: 1,
  createdAt: 1,
  updatedAt: 1,
  version: 1,
};

const account = {
  id: ACCOUNT_ID,
  slug: 'max',
  name: 'Max',
  configDir: '/data/accounts/max',
  enabled: true,
  fallback: false,
  limitFiveHour: null,
  limitWeek: null,
  hasRunToken: false,
  createdAt: 1,
  updatedAt: 1,
  version: 1,
};

const routes = {
  'GET /api/v1/dispatcher/config': () => json(200, configView()),
  'GET /api/v1/dispatcher/prompts': () =>
    json(200, {
      items: [
        {
          kind: 'work',
          label: 'Work',
          default: 'Work {{ticketId}}',
          template: null,
          placeholders: [],
          required: [],
        },
      ],
      version: 1,
    }),
  'GET /api/v1/accounts': () => json(200, { items: [account], accountsDir: '/data/accounts' }),
  'GET /api/v1/customizations': () => json(200, { items: [customization] }),
  'GET /api/v1/snippets': () => json(200, { items: [snippet] }),
};

function nav() {
  return screen.getByRole('navigation', { name: 'Settings sections' });
}

async function typeInDispatcher() {
  const form = await screen.findByRole('form', { name: 'Dispatcher configuration' });
  await userEvent.type(
    within(form).getByRole('textbox', { name: 'Never tickets with label' }),
    'x',
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe('unsaved edits when the section changes', () => {
  it('asks, stays on no and leaves on yes', async () => {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    const { router } = renderApp('/settings#dispatcher');
    await typeInDispatcher();

    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(confirm).toHaveBeenCalledOnce();
    expect(router.state.location.hash).toBe('#dispatcher');
    expect(screen.getByRole('form', { name: 'Dispatcher configuration' })).toBeInTheDocument();

    confirm.mockReturnValue(true);
    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(router.state.location.hash).toBe('#projects');
  });

  it('does not ask for a change of sub-page or when nothing was edited', async () => {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    renderApp('/settings#dispatcher');
    await typeInDispatcher();
    await userEvent.click(within(nav()).getByRole('link', { name: 'Merge and worktrees' }));
    expect(confirm).not.toHaveBeenCalled();
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Merge and worktrees');
  });

  it('does not ask without edits', async () => {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    renderApp('/settings#dispatcher');
    await screen.findByRole('form', { name: 'Dispatcher configuration' });
    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(confirm).not.toHaveBeenCalled();
    expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toBeInTheDocument();
  });

  it('keeps asking while one of two forms still holds edits', async () => {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    renderApp('/settings#dispatcher/prompts');
    const section = await screen.findByRole('region', { name: 'Prompts' });
    await userEvent.type(within(section).getByRole('textbox', { name: 'Work template' }), ' x');
    await userEvent.click(within(nav()).getByRole('link', { name: 'Operation' }));
    await typeInDispatcher();
    await userEvent.keyboard('{Backspace}');

    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(confirm).toHaveBeenCalledOnce();
  });

  it('asks again for the back button and stays on no', async () => {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    const { router } = renderApp('/settings#projects');
    await act(async () => {
      await router.navigate('/settings#dispatcher');
    });
    await typeInDispatcher();

    await act(async () => {
      await router.navigate(-1);
    });
    expect(confirm).toHaveBeenCalledOnce();
    expect(router.state.location.hash).toBe('#dispatcher');

    confirm.mockReturnValue(true);
    await act(async () => {
      await router.navigate(-1);
    });
    expect(router.state.location.hash).toBe('#projects');
  });

  it('asks for a typed address of another section', async () => {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    const { router } = renderApp('/settings#dispatcher');
    await typeInDispatcher();
    await act(async () => {
      await router.navigate('/settings#accounts');
    });
    expect(confirm).toHaveBeenCalledOnce();
    expect(router.state.location.hash).toBe('#dispatcher');
  });

  it('asks before the main navigation leaves the settings', async () => {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    const { router } = renderApp('/settings#dispatcher');
    await typeInDispatcher();

    await userEvent.click(
      within(screen.getByRole('navigation', { name: 'Main navigation' })).getByRole('link', {
        name: 'Inbox',
      }),
    );
    expect(confirm).toHaveBeenCalledOnce();
    expect(router.state.location.pathname).toBe('/settings');

    confirm.mockReturnValue(true);
    await userEvent.click(
      within(screen.getByRole('navigation', { name: 'Main navigation' })).getByRole('link', {
        name: 'Inbox',
      }),
    );
    expect(router.state.location.pathname).toBe('/inbox');
  });
});

describe('unsaved edits when the page unloads', () => {
  function unload() {
    const event = createEvent('beforeunload', window, { cancelable: true });
    fireEvent(window, event);
    return event.defaultPrevented;
  }

  it('asks the browser to confirm with edits and not without', async () => {
    fakeApi(routes);
    renderApp('/settings#dispatcher');
    await screen.findByRole('form', { name: 'Dispatcher configuration' });
    expect(unload()).toBe(false);
    await typeInDispatcher();
    expect(unload()).toBe(true);
  });

  it('stops asking once the page is gone', async () => {
    fakeApi(routes);
    const { unmount } = renderApp('/settings#dispatcher');
    await typeInDispatcher();
    unmount();
    expect(unload()).toBe(false);
  });
});

describe('every form that holds unsent text reports it', () => {
  async function guarded(path: string, edit: () => Promise<void>) {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    const { router } = renderApp(path);
    await edit();
    await userEvent.click(within(nav()).getByRole('link', { name: 'Security' }));
    expect(confirm).toHaveBeenCalledOnce();
    expect(router.state.location.hash).toBe(path.replace('/settings', ''));
  }

  async function unguarded(path: string, look: () => Promise<unknown>) {
    fakeApi(routes);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    renderApp(path);
    await look();
    await userEvent.click(within(nav()).getByRole('link', { name: 'Security' }));
    expect(confirm).not.toHaveBeenCalled();
  }

  it('the new project', async () => {
    const form = () => screen.getByRole('form', { name: 'New project' });
    await guarded('/settings#projects', async () => {
      await userEvent.type(within(form()).getByRole('textbox', { name: 'Key' }), 'AB');
    });
  });

  it('a new project form that is empty does not', async () => {
    await unguarded('/settings#projects', () => screen.findByRole('form', { name: 'New project' }));
  });

  it('the new account', async () => {
    await guarded('/settings#accounts', async () => {
      const form = await screen.findByRole('form', { name: 'New account' });
      await userEvent.type(within(form).getByRole('textbox', { name: 'Name' }), 'W');
    });
  });

  it('the run token of an account', async () => {
    await guarded('/settings#accounts', async () => {
      const row = await screen.findByRole('listitem', { name: 'Max' });
      await userEvent.type(within(row).getByLabelText('Run token'), 'sk-ant');
    });
  });

  it('the new customization', async () => {
    await guarded('/settings#customizations', async () => {
      const form = await screen.findByRole('form', { name: 'New customization' });
      await userEvent.type(within(form).getByRole('textbox', { name: 'Name' }), 'my-skill');
    });
  });

  it('an edit of a customization', async () => {
    await guarded('/settings#customizations', async () => {
      await userEvent.click(await screen.findByRole('button', { name: 'Edit review' }));
      const editor = screen.getByRole('form', { name: 'Edit review' });
      await userEvent.type(within(editor).getByRole('textbox'), ' more');
    });
  });

  it('the new snippet', async () => {
    await guarded('/settings#snippets', async () => {
      const form = await screen.findByRole('form', { name: 'New snippet' });
      await userEvent.type(within(form).getByRole('textbox', { name: 'Name' }), 'Mine');
    });
  });

  it('an edit of a snippet', async () => {
    await guarded('/settings#snippets', async () => {
      await userEvent.click(await screen.findByRole('button', { name: 'Edit Red links' }));
      const editor = screen.getByRole('form', { name: 'Edit Red links' });
      await userEvent.type(within(editor).getByRole('textbox', { name: 'Name of Red links' }), 'x');
    });
  });

  it('a prompt template', async () => {
    await guarded('/settings#dispatcher/prompts', async () => {
      const section = await screen.findByRole('region', { name: 'Prompts' });
      await userEvent.type(within(section).getByRole('textbox', { name: 'Work template' }), ' x');
    });
  });
});
