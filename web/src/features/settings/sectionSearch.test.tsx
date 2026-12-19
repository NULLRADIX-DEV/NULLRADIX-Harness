import { queryAllByRole, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { configView } from '../../test/dispatcherFixture';
import { fakeApi, json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { teamServer, template } from '../../test/teamServer';
import { SECTIONS, sectionMatches, type SettingsSectionDef } from './sections';

const PROJECT_ID = '0190a0b0-0000-7000-8000-000000000001';
const CONTROLS = ['textbox', 'combobox', 'checkbox', 'switch', 'group'] as const;

// What a person could type to find a field: names of controls and headings outside of lists.
function searchable(root: HTMLElement): string[] {
  const found = new Set<string>();
  const take = (name: string, element: Element) => {
    if (!element.closest('li, .account-picker') && name !== '') found.add(name);
    return true;
  };
  for (const role of CONTROLS) queryAllByRole(root, role, { hidden: true, name: take });
  queryAllByRole(root, 'heading', { hidden: true, level: 3, name: take });
  queryAllByRole(root, 'heading', { hidden: true, level: 4, name: take });
  return [...found];
}

// The page and every dialog its buttons open, such as the form for a new entry.
async function searchableWithDialogs(root: HTMLElement): Promise<string[]> {
  const found = searchable(root);
  const openers = queryAllByRole(root, 'button').filter(
    (button) => button.getAttribute('aria-haspopup') === 'dialog' && !button.closest('li'),
  );
  for (const opener of openers) {
    found.push(opener.getAttribute('aria-label') ?? opener.textContent);
    await userEvent.click(opener);
    found.push(...searchable(screen.getByRole('dialog')));
    await userEvent.keyboard('{Escape}');
  }
  return found;
}

function dispatcherApi() {
  fakeApi({
    'GET /api/v1/dispatcher/config': () => json(200, configView()),
    'GET /api/v1/accounts': () => json(200, { items: [], accountsDir: '/data/accounts' }),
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
  });
}

async function shown(section: SettingsSectionDef): Promise<HTMLElement> {
  if (section.id === 'dispatcher') {
    dispatcherApi();
    renderApp('/settings#dispatcher');
    await screen.findByRole('form', { name: 'Dispatcher configuration' });
    await screen.findByRole('group', { name: 'Kind of run', hidden: true });
  } else if (section.id === 'plugin') {
    fakeApi({
      'GET /api/v1/plugin': () =>
        json(200, {
          daemonVersion: '0.9.0',
          stagedVersion: null,
          accounts: [
            {
              name: 'Private',
              folder: '/home/me/.claude',
              installedVersion: null,
              state: 'not-installed',
              problem: null,
            },
          ],
        }),
    });
    renderApp('/settings#plugin');
    await screen.findByRole('button', { name: 'Install plugin' });
  } else if (section.id === 'backups') {
    fakeApi({
      'GET /api/v1/backups': () =>
        json(200, {
          settings: { enabled: true, intervalHours: 24, keep: 7, folder: null, version: null },
          folder: '/data/backups',
          items: [],
          restoring: false,
        }),
    });
    renderApp('/settings#backups');
    await screen.findByRole('switch', { name: 'Back up on a schedule' });
  } else if (section.id === 'memory-backup') {
    fakeApi({
      'GET /api/v1/memory/backup': () =>
        json(200, {
          settings: { path: null, enabled: false, push: false, remote: 'origin' },
          status: {
            pending: false,
            running: false,
            lastRunAt: null,
            lastCommit: null,
            lastCommitAt: null,
            lastPushAt: null,
            lastError: null,
            entries: 0,
            skippedSecrets: 0,
          },
        }),
    });
    renderApp('/settings#memory-backup');
    await screen.findByRole('switch', { name: 'Back up memory to git' });
  } else if (section.id === 'ticket-templates') {
    fakeApi({
      'GET /api/v1/projects': () =>
        json(200, {
          items: [
            { id: PROJECT_ID, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
          ],
        }),
      'GET /api/v1/boards': () => json(200, { items: [] }),
      [`GET /api/v1/projects/${PROJECT_ID}/ticket-templates`]: () =>
        json(200, { items: [], version: 0 }),
    });
    renderApp('/settings#ticket-templates');
    await screen.findByRole('button', { name: 'New template' });
  } else if (section.id === 'teams') {
    teamServer([template('default', { isDefault: true })]);
    renderApp('/settings#teams');
    await screen.findByRole('list', { name: 'Team templates' });
  } else {
    renderApp(`/settings#${section.id}`);
    await screen.findByRole('heading', { level: 2 });
  }
  const content = document.querySelector<HTMLElement>('.settings-content');
  if (!content) throw new Error('the settings content is missing');
  return content;
}

describe('the filter', () => {
  it.each(SECTIONS.map((section) => [section.id, section] as const))(
    'finds %s by every label, heading and control name on its pages',
    async (_id, section) => {
      const content = await shown(section);
      const texts = await searchableWithDialogs(content);
      expect(texts.length).toBeGreaterThan(0);
      expect(texts.filter((text) => !sectionMatches(section, text))).toEqual([]);
    },
  );

  it.each([
    ['escalation', 'dispatcher'],
    ['strategy', 'dispatcher'],
    ['approval', 'dispatcher'],
    ['reserve', 'dispatcher'],
    ['timeout', 'dispatcher'],
    ['setup', 'dispatcher'],
    ['attempts', 'dispatcher'],
    ['label', 'dispatcher'],
    ['template', 'dispatcher'],
    ['acceptance', 'dispatcher'],
    ['allowed tools', 'dispatcher'],
    ['merge strategy', 'dispatcher'],
  ])('finds the dispatcher for the word %s', (word, id) => {
    const found = SECTIONS.filter((section) => sectionMatches(section, word)).map(({ id: x }) => x);
    expect(found).toContain(id);
  });
});
