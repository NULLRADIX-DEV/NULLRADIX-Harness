import { act, createEvent, fireEvent, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { configView } from '../../test/dispatcherFixture';
import { fakeApi, json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import type { Account, AccountStatus } from '../accounts/queries';
import type { Customization } from '../customizations/queries';
import type { Project } from '../projects/queries';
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

const project: Project = {
  id: '0190a0b0-0000-7000-8000-000000000001',
  key: 'ARC',
  name: 'Arches',
  createdAt: 1,
  updatedAt: 1,
  version: 1,
};

const account: Account = {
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

const status: AccountStatus = {
  accountId: ACCOUNT_ID,
  slug: 'max',
  loggedIn: false,
  email: null,
  folder: '/data/accounts/max',
  usage: {
    available: false,
    reason: 'no-login',
    plan: null,
    fiveHour: null,
    sevenDay: null,
    fetchedAt: null,
  },
  login: { state: 'running', startedAt: 1, url: null, output: '' },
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
        {
          kind: 'plan',
          label: 'Planning',
          default: 'Plan {{ticketId}}',
          template: null,
          placeholders: [],
          required: [],
        },
      ],
      version: 1,
    }),
  'GET /api/v1/accounts': () => json(200, { items: [account], accountsDir: '/data/accounts' }),
  'GET /api/v1/accounts/usage': () => json(200, { items: [status] }),
  'GET /api/v1/projects': () => json(200, { items: [project] }),
  'GET /api/v1/customizations': () => json(200, { items: [customization] }),
  'GET /api/v1/snippets': () => json(200, { items: [snippet] }),
};

function nav() {
  return screen.getByRole('navigation', { name: 'Settings sections' });
}

function question() {
  return screen.queryByRole('alertdialog', { name: 'Leave without saving?' });
}

async function answer(button: 'Stay' | 'Leave') {
  const dialog = question();
  if (!dialog) throw new Error('the question about unsaved edits is not shown');
  await userEvent.click(within(dialog).getByRole('button', { name: button }));
}

async function typeInDispatcher() {
  const form = await screen.findByRole('form', { name: 'Dispatcher configuration' });
  await userEvent.type(
    within(form).getByRole('combobox', { name: 'Never tickets with label' }),
    'x',
  );
}

describe('unsaved edits when the section changes', () => {
  it('asks, stays on Stay and leaves on Leave', async () => {
    fakeApi(routes);
    const { router } = renderApp('/settings#dispatcher');
    await typeInDispatcher();

    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(question()).toHaveAccessibleDescription(/lost when you leave/);
    await answer('Stay');
    expect(question()).toBeNull();
    expect(router.state.location.hash).toBe('#dispatcher');
    expect(screen.getByRole('form', { name: 'Dispatcher configuration' })).toBeInTheDocument();

    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    await answer('Leave');
    expect(question()).toBeNull();
    expect(router.state.location.hash).toBe('#projects');
  });

  it('puts the focus on Stay and stays on Escape', async () => {
    fakeApi(routes);
    const { router } = renderApp('/settings#dispatcher');
    await typeInDispatcher();
    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(screen.getByRole('button', { name: 'Stay' })).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(question()).toBeNull();
    expect(router.state.location.hash).toBe('#dispatcher');
  });

  it('does not ask for a change of sub-page', async () => {
    fakeApi(routes);
    renderApp('/settings#dispatcher');
    await typeInDispatcher();
    await userEvent.click(within(nav()).getByRole('link', { name: 'Merge and worktrees' }));
    expect(question()).toBeNull();
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Merge and worktrees');
  });

  it('does not ask without edits', async () => {
    fakeApi(routes);
    renderApp('/settings#dispatcher');
    await screen.findByRole('form', { name: 'Dispatcher configuration' });
    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(question()).toBeNull();
    expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toBeInTheDocument();
  });

  it('keeps asking while one of two forms still holds edits', async () => {
    fakeApi(routes);
    renderApp('/settings#dispatcher/prompts');
    const section = await screen.findByRole('region', { name: 'Prompts' });
    await userEvent.type(within(section).getByRole('textbox', { name: 'Work template' }), ' x');
    await userEvent.click(within(nav()).getByRole('link', { name: 'Operation' }));
    await typeInDispatcher();
    await userEvent.keyboard('{Backspace}');

    await userEvent.click(within(nav()).getByRole('link', { name: 'Projects' }));
    expect(question()).not.toBeNull();
  });

  it('asks again for the back button and leaves on Leave', async () => {
    fakeApi(routes);
    const { router } = renderApp('/settings#projects');
    await act(async () => {
      await router.navigate('/settings#dispatcher');
    });
    await typeInDispatcher();

    await act(async () => {
      await router.navigate(-1);
    });
    await answer('Stay');
    expect(router.state.location.hash).toBe('#dispatcher');

    await act(async () => {
      await router.navigate(-1);
    });
    await answer('Leave');
    expect(router.state.location.hash).toBe('#projects');
  });

  it('asks for a typed address of another section', async () => {
    fakeApi(routes);
    const { router } = renderApp('/settings#dispatcher');
    await typeInDispatcher();
    await act(async () => {
      await router.navigate('/settings#accounts');
    });
    expect(question()).not.toBeNull();
    await answer('Stay');
    expect(router.state.location.hash).toBe('#dispatcher');
  });

  it('asks before the main navigation leaves the settings', async () => {
    fakeApi(routes);
    const { router } = renderApp('/settings#dispatcher');
    await typeInDispatcher();
    const inbox = () =>
      within(screen.getByRole('navigation', { name: 'Main navigation' })).getByRole('link', {
        name: 'Inbox',
      });

    await userEvent.click(inbox());
    await answer('Stay');
    expect(router.state.location.pathname).toBe('/settings');

    await userEvent.click(inbox());
    await answer('Leave');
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
    const { router } = renderApp(path);
    await edit();
    await userEvent.click(within(nav()).getByRole('link', { name: 'Security' }));
    expect(question()).not.toBeNull();
    await answer('Stay');
    expect(router.state.location.hash).toBe(path.replace('/settings', ''));
  }

  it('the new project', async () => {
    await guarded('/settings#projects', async () => {
      const form = await screen.findByRole('form', { name: 'New project' });
      await userEvent.type(within(form).getByRole('textbox', { name: 'Key' }), 'AB');
    });
  });

  it('a new project form that is empty does not', async () => {
    fakeApi(routes);
    renderApp('/settings#projects');
    await screen.findByRole('form', { name: 'New project' });
    await userEvent.click(within(nav()).getByRole('link', { name: 'Security' }));
    expect(question()).toBeNull();
  });

  it('the rename of a project', async () => {
    await guarded('/settings#projects', async () => {
      await userEvent.click(await screen.findByRole('button', { name: 'Rename ARC' }));
      const form = screen.getByRole('form', { name: 'Rename ARC' });
      await userEvent.type(within(form).getByRole('textbox'), ' more');
    });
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

  it('the rename of an account', async () => {
    await guarded('/settings#accounts', async () => {
      await userEvent.click(await screen.findByRole('button', { name: 'Rename Max' }));
      const form = screen.getByRole('form', { name: 'Rename Max' });
      await userEvent.type(within(form).getByRole('textbox'), ' more');
    });
  });

  it('a limit that is typed and not yet sent', async () => {
    await guarded('/settings#accounts', async () => {
      const row = await screen.findByRole('listitem', { name: 'Max' });
      await userEvent.type(
        within(row).getByRole('textbox', { name: '5 hours limit in percent' }),
        '5',
      );
    });
  });

  it('the code of a login', async () => {
    await guarded('/settings#accounts', async () => {
      const row = await screen.findByRole('listitem', { name: 'Max' });
      const box = await within(row).findByRole('textbox', { name: 'Code from the browser' });
      await userEvent.type(box, 'abc');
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

describe('the kind of run in the prompts', () => {
  async function editWork() {
    fakeApi(routes);
    renderApp('/settings#dispatcher/prompts');
    const section = await screen.findByRole('region', { name: 'Prompts' });
    await userEvent.type(within(section).getByRole('textbox', { name: 'Work template' }), ' more');
    return section;
  }

  it('asks before another kind drops the template that was changed', async () => {
    const section = await editWork();
    await userEvent.click(within(section).getByRole('button', { name: 'Planning' }));
    expect(question()).toHaveAccessibleDescription(/another kind of run/);
    await answer('Stay');
    expect(within(section).getByRole('textbox', { name: 'Work template' })).toHaveValue(
      'Work {{ticketId}} more',
    );
    expect(within(section).getByRole('button', { name: 'Work' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
  });

  it('opens the other kind on Leave', async () => {
    const section = await editWork();
    await userEvent.click(within(section).getByRole('button', { name: 'Planning' }));
    await answer('Leave');
    expect(within(section).getByRole('textbox', { name: 'Planning template' })).toHaveValue(
      'Plan {{ticketId}}',
    );
  });

  it('switches without asking while nothing was changed', async () => {
    fakeApi(routes);
    renderApp('/settings#dispatcher/prompts');
    const section = await screen.findByRole('region', { name: 'Prompts' });
    await userEvent.click(within(section).getByRole('button', { name: 'Planning' }));
    expect(question()).toBeNull();
    expect(within(section).getByRole('textbox', { name: 'Planning template' })).toBeInTheDocument();
  });

  it('does not ask for the kind that is already open', async () => {
    const section = await editWork();
    await userEvent.click(within(section).getByRole('button', { name: 'Work' }));
    expect(question()).toBeNull();
  });
});
