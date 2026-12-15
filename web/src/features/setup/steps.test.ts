import { describe, expect, it } from 'vitest';
import type { SetupStep } from '../../shared/lib/interfaceSettings';
import { board } from '../../test/boardServer';
import {
  claudeAccount,
  linkedBoard,
  loginOf,
  pluginAccount,
  pluginStatus,
} from '../../test/setupServer';
import type { CodexCli } from '../accounts/queries';
import { setupSteps, type Reading, type SetupInput, type SetupStepInfo } from './steps';

const loaded = <T>(data: T): Reading<T> => ({ data, error: null });
const loading = <T>(): Reading<T> => ({ data: undefined, error: null });
const failed = <T>(error: string): Reading<T> => ({ data: undefined, error });

// Everything read and every step open, as on a fresh install.
function fresh(changes: Partial<SetupInput> = {}): SetupInput {
  return {
    accounts: loaded({ accountsDir: '/accounts', items: [] }),
    usage: loaded({ enabled: false, items: [] }),
    plugin: loaded(pluginStatus()),
    boards: loaded([]),
    themes: loaded({ active: 'nullradix', items: [] }),
    skipped: [],
    ...changes,
  };
}

function step(id: SetupStep, changes: Partial<SetupInput> = {}): SetupStepInfo {
  const found = setupSteps(fresh(changes)).steps.find((candidate) => candidate.id === id);
  if (!found) throw new Error(`no step ${id}`);
  return found;
}

const withAccounts = (...items: ReturnType<typeof claudeAccount>[]) =>
  loaded({ accountsDir: '/accounts', items });

describe('setupSteps', () => {
  it('lists the five steps in order, all open on a fresh install', () => {
    const { steps, open, finished, allDone } = setupSteps(fresh());
    expect(steps.map((each) => each.id)).toEqual([
      'account',
      'plugin',
      'board',
      'repository',
      'theme',
    ]);
    expect(steps.map((each) => each.title)).toEqual([
      'Connect an account',
      'Install the Claude plugin',
      'Create a project and a board',
      'Link a repository',
      'Pick a look',
    ]);
    expect(steps.every((each) => each.state === 'open')).toBe(true);
    expect([open, finished, allDone]).toEqual([5, 0, false]);
  });

  describe('account', () => {
    it('is open without an account and leads to the accounts', () => {
      const info = step('account');
      expect(info.state).toBe('open');
      expect(info.action).toEqual({ label: 'Open accounts', to: '/settings#accounts' });
    });

    it('does not count a disabled account or one of another kind', () => {
      expect(
        step('account', { accounts: withAccounts(claudeAccount({ enabled: false })) }).state,
      ).toBe('open');
      expect(
        step('account', { accounts: withAccounts(claudeAccount({ kind: 'openrouter' })) }).state,
      ).toBe('open');
    });

    it('counts an enabled Codex account and waits for its login like a Claude one', () => {
      const accounts = withAccounts(claudeAccount({ kind: 'codex' }));
      const off = loaded({ enabled: false, items: [] });
      expect(step('account', { accounts, usage: off }).state).toBe('done');
      const out = loaded({ enabled: true, items: [loginOf(false)] });
      const info = step('account', { accounts, usage: out });
      expect(info.state).toBe('open');
      expect(info.detail).toBe('No account is logged in yet.');
      expect(
        step('account', { accounts, usage: loaded({ enabled: true, items: [loginOf(true)] }) })
          .state,
      ).toBe('done');
    });

    describe('with a Codex account', () => {
      const accounts = withAccounts(claudeAccount({ kind: 'codex' }));
      const cli = (changes: Partial<CodexCli>) =>
        loaded<CodexCli>({
          status: 'found',
          version: '0.162.1',
          outdated: false,
          minimum: '0.162.0',
          reason: null,
          ...changes,
        });

      it('shows the version of the CLI found', () => {
        const info = step('account', { accounts, codexCli: cli({}) });
        expect(info.state).toBe('done');
        expect(info.detail).toBe('Codex CLI 0.162.1 found.');
        expect(info.action).toBeUndefined();
      });

      it('notes an old version and stays done', () => {
        const info = step('account', {
          accounts,
          codexCli: cli({ version: '0.150.0', outdated: true }),
        });
        expect(info.state).toBe('done');
        expect(info.detail).toBe(
          'Codex CLI 0.150.0 found, older than 0.162.0 - update it with codex update.',
        );
      });

      it('opens the step with the Codex command setting when the CLI is not found', () => {
        const info = step('account', {
          accounts,
          codexCli: cli({ status: 'not-found', version: null }),
        });
        expect(info.state).toBe('open');
        expect(info.detail).toBe('Codex CLI not found - install it or set its command.');
        expect(info.action).toEqual({
          label: 'Set the Codex command',
          to: '/settings#dispatcher/claude',
        });
      });

      it('keeps what else is missing beside a missing CLI', () => {
        const out = loaded({ enabled: true, items: [loginOf(false)] });
        const info = step('account', {
          accounts,
          usage: out,
          codexCli: cli({ status: 'not-found', version: null }),
        });
        expect(info.detail).toBe(
          'Codex CLI not found - install it or set its command. No account is logged in yet.',
        );
      });

      it('says why a check failed', () => {
        const info = step('account', {
          accounts,
          codexCli: cli({ status: 'failed', version: null, reason: 'no answer within 10 s' }),
        });
        expect(info.state).toBe('open');
        expect(info.detail).toBe('Codex CLI could not be checked: no answer within 10 s.');
        expect(info.failed).toBe(false);
      });

      it('ignores a CLI not checked, still loading or unreadable', () => {
        const plain = step('account', { accounts });
        expect(step('account', { accounts, codexCli: cli({ status: 'not-checked' }) })).toEqual(
          plain,
        );
        expect(step('account', { accounts, codexCli: loading() })).toEqual(plain);
        expect(step('account', { accounts, codexCli: failed('down') })).toEqual(plain);
      });

      it('does not ask about the CLI of a disabled Codex account or a Claude one', () => {
        for (const items of [
          withAccounts(claudeAccount({ kind: 'codex', enabled: false })),
          withAccounts(claudeAccount()),
        ]) {
          const info = step('account', {
            accounts: items,
            codexCli: cli({ status: 'not-found', version: null }),
          });
          expect(info.detail ?? '').not.toContain('Codex CLI');
        }
      });
    });

    it('is done with an enabled Claude account while the usage is off', () => {
      const accounts = withAccounts(claudeAccount());
      const usage = loaded({ enabled: false, items: [loginOf(null)] });
      expect(step('account', { accounts, usage }).state).toBe('done');
    });

    it('trusts a logged-out reading only while the usage is on', () => {
      const accounts = withAccounts(claudeAccount());
      const usage = loaded({ enabled: false, items: [loginOf(false)] });
      expect(step('account', { accounts, usage }).state).toBe('done');
    });

    it('stays open with Log in when the usage is on and every account is logged out', () => {
      const accounts = withAccounts(claudeAccount());
      const usage = loaded({ enabled: true, items: [loginOf(false)] });
      const info = step('account', { accounts, usage });
      expect(info.state).toBe('open');
      expect(info.action).toEqual({ label: 'Log in', to: '/settings#accounts' });
    });

    it('is done when one account is logged in or the reading does not list it', () => {
      const other = '0190a0b0-0000-7000-8000-0000000000a2';
      const accounts = withAccounts(claudeAccount(), claudeAccount({ id: other }));
      const mixed = loaded({ enabled: true, items: [loginOf(false), loginOf(true, other)] });
      expect(step('account', { accounts, usage: mixed }).state).toBe('done');
      const unlisted = loaded({ enabled: true, items: [loginOf(false, other)] });
      expect(step('account', { accounts, usage: unlisted }).state).toBe('done');
    });

    it('ignores a disabled account when it asks whether all are logged out', () => {
      const other = '0190a0b0-0000-7000-8000-0000000000a2';
      const accounts = withAccounts(claudeAccount(), claudeAccount({ id: other, enabled: false }));
      const usage = loaded({ enabled: true, items: [loginOf(false), loginOf(true, other)] });
      expect(step('account', { accounts, usage }).state).toBe('open');
    });

    it('has no way to skip it', () => {
      expect(step('account').skip).toBeUndefined();
    });
  });

  describe('plugin', () => {
    it('is open when no account folder exists', () => {
      const info = step('plugin');
      expect(info.state).toBe('open');
      expect(info.detail).toBe('No Claude folder was found.');
    });

    it.each(['not-installed', 'outdated', 'failed'] as const)(
      'is open while an account is %s',
      (state) => {
        const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
        const info = step('plugin', {
          plugin: loaded(pluginStatus(current, pluginAccount({ state }))),
        });
        expect(info.state).toBe('open');
        expect(info.detail).toBe('1 account of 2 without the current plugin.');
      },
    );

    it('is done when every account is current', () => {
      const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
      expect(step('plugin', { plugin: loaded(pluginStatus(current, current)) }).state).toBe('done');
    });

    it('has no link, as it installs in place', () => {
      expect(step('plugin').action).toBeUndefined();
    });
  });

  describe('board', () => {
    it('is open without a board and leads to the new board dialog', () => {
      const info = step('board');
      expect(info.state).toBe('open');
      expect(info.action).toEqual({ label: 'New board', to: '/board?newBoard=1' });
    });

    it('is done with a board', () => {
      expect(step('board', { boards: loaded([board()]) }).state).toBe('done');
    });
  });

  describe('repository', () => {
    it('waits for a board and has no link before it', () => {
      const info = step('repository');
      expect(info.state).toBe('open');
      expect(info.detail).toBe('Create a board first.');
      expect(info.action).toBeUndefined();
    });

    it('leads to the first board without a repository', () => {
      const second = '0190a0b0-0000-7000-8000-0000000000b2';
      const info = step('repository', {
        boards: loaded([board({ name: 'Main' }), board({ id: second, name: 'Side' })]),
      });
      expect(info.state).toBe('open');
      expect(info.detail).toBe('Main has no repository.');
      expect(info.action).toEqual({
        label: 'Link repository',
        to: `/board?board=${board().id}&repository=1`,
      });
    });

    it('is done when any board has a repository', () => {
      const second = '0190a0b0-0000-7000-8000-0000000000b2';
      const boards = loaded([board(), linkedBoard({ id: second, name: 'Side' })]);
      expect(step('repository', { boards }).state).toBe('done');
    });
  });

  describe('theme', () => {
    it('is open with the default theme and leads to the themes', () => {
      const info = step('theme');
      expect(info.state).toBe('open');
      expect(info.action).toEqual({ label: 'Choose a theme', to: '/settings#themes' });
      expect(info.skip).toBe('Keep this look');
    });

    it('is done with another theme, an installed one or a color mode', () => {
      for (const active of ['night-blue', 'dark', 'system']) {
        expect(step('theme', { themes: loaded({ active, items: [] }) }).state).toBe('done');
      }
    });
  });

  describe('skipping', () => {
    it('shows a skipped step as skipped, without its buttons', () => {
      const info = step('board', { skipped: ['board'] });
      expect(info.state).toBe('skipped');
      expect(info.skip).toBeUndefined();
    });

    it('lets the data win when a skipped step turns out done', () => {
      const themes = loaded({ active: 'dark', items: [] });
      expect(step('theme', { themes, skipped: ['theme'] }).state).toBe('done');
    });

    it('offers Skip on every step but the account', () => {
      const labels = setupSteps(fresh()).steps.map((each) => each.skip);
      expect(labels).toEqual([undefined, 'Skip', 'Skip', 'Skip', 'Keep this look']);
    });

    it('counts a skipped step as finished and finishes the guide when none is left', () => {
      const all: SetupStep[] = ['account', 'plugin', 'board', 'repository', 'theme'];
      const result = setupSteps(fresh({ skipped: all }));
      expect(result.steps.every((each) => each.state === 'skipped')).toBe(true);
      expect([result.open, result.finished, result.allDone]).toEqual([0, 5, true]);
    });
  });

  describe('a check that fails or loads', () => {
    it('opens the step with the error and never counts it as done', () => {
      const info = step('board', { boards: failed('Could not read the boards.') });
      expect(info.state).toBe('open');
      expect(info.failed).toBe(true);
      expect(info.detail).toBe('Could not read the boards.');
    });

    it('opens the repository step on a failed board read too', () => {
      const info = step('repository', { boards: failed('Could not read the boards.') });
      expect([info.state, info.failed]).toEqual(['open', true]);
    });

    it('opens the account step on a failed usage read only once an account exists', () => {
      const accounts = withAccounts(claudeAccount());
      const info = step('account', {
        accounts,
        usage: failed('Could not read the Claude logins.'),
      });
      expect([info.state, info.failed, info.detail]).toEqual([
        'open',
        true,
        'Could not read the Claude logins.',
      ]);
      expect(step('account', { usage: failed('x') }).failed).toBe(false);
    });

    it('lets a skipped step stay skipped when its check fails', () => {
      const info = step('plugin', {
        plugin: failed('Could not read the plugin state.'),
        skipped: ['plugin'],
      });
      expect([info.state, info.failed, info.detail]).toEqual(['skipped', false, undefined]);
    });

    it('shows a step still loading as loading, neither open nor finished', () => {
      const result = setupSteps(fresh({ plugin: loading(), themes: loading() }));
      expect(result.steps.map((each) => each.state)).toEqual([
        'open',
        'loading',
        'open',
        'open',
        'loading',
      ]);
      expect([result.open, result.finished, result.allDone]).toEqual([3, 0, false]);
    });

    it('is not all done while a step is still loading', () => {
      const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
      const result = setupSteps(
        fresh({
          accounts: withAccounts(claudeAccount()),
          plugin: loaded(pluginStatus(current)),
          boards: loaded([linkedBoard()]),
          themes: loading(),
        }),
      );
      expect([result.finished, result.allDone]).toEqual([4, false]);
    });
  });

  it('is all done when every step is done', () => {
    const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
    const result = setupSteps(
      fresh({
        accounts: withAccounts(claudeAccount()),
        plugin: loaded(pluginStatus(current)),
        boards: loaded([linkedBoard()]),
        themes: loaded({ active: 'dark', items: [] }),
      }),
    );
    expect([result.open, result.finished, result.allDone]).toEqual([0, 5, true]);
    expect(result.steps.every((each) => each.action === undefined && each.skip === undefined)).toBe(
      true,
    );
  });
});
