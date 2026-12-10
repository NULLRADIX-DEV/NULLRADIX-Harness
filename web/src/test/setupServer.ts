import type { Account, AccountStatus } from '../features/accounts/queries';
import type { Board } from '../features/boards/queries';
import type { InterfaceSettings } from '../shared/lib/interfaceSettings';
import type { PluginAccount, PluginStatus } from '../shared/query/plugin';
import { board } from './boardServer';
import { fakeApi, interfaceServer, json, type Handler } from './fakeApi';

export const CLAUDE_ID = '0190a0b0-0000-7000-8000-0000000000a1';

export function claudeAccount(changes: Partial<Account> = {}): Account {
  return {
    id: CLAUDE_ID,
    slug: 'max',
    name: 'Max',
    configDir: '/accounts/max',
    enabled: true,
    fallback: false,
    limitFiveHour: null,
    limitWeek: null,
    kind: 'claude',
    hasRunToken: false,
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    ...changes,
  };
}

// What the usage route says of an account: `null` while the usage reading is off.
export function loginOf(loggedIn: boolean | null, accountId = CLAUDE_ID): AccountStatus {
  return {
    accountId,
    slug: 'max',
    loggedIn,
    folder: '/accounts/max',
    usage: { available: false, reason: 'off', plan: null, fiveHour: null, sevenDay: null },
  };
}

export function pluginAccount(changes: Partial<PluginAccount> = {}): PluginAccount {
  return {
    name: 'Max',
    folder: '/accounts/max',
    installedVersion: null,
    state: 'not-installed',
    problem: null,
    ...changes,
  };
}

export function pluginStatus(...accounts: PluginAccount[]): PluginStatus {
  return { daemonVersion: '0.9.0', stagedVersion: null, accounts };
}

export function linkedBoard(changes: Partial<Board> = {}): Board {
  return board({
    repositoryId: '0190a0b0-0000-7000-8000-0000000000d1',
    repositoryName: 'app',
    ...changes,
  });
}

export interface SetupData {
  accounts: Account[];
  usage: { enabled: boolean; items: AccountStatus[] };
  plugin: PluginStatus;
  boards: Board[];
  // the chosen theme, as the themes route names it
  active: string;
}

// A fresh install as the daemon reports it; a test changes `data` to move the steps on.
export function setupServer(
  overrides: Partial<SetupData> = {},
  settings: Partial<InterfaceSettings> = {},
  routes: Record<string, Handler> = {},
) {
  const data: SetupData = {
    accounts: [],
    usage: { enabled: false, items: [] },
    plugin: pluginStatus(),
    boards: [],
    active: 'nullradix',
    ...overrides,
  };
  const saved = interfaceServer(settings);
  const api = fakeApi({
    'GET /api/v1/accounts': () => json(200, { accountsDir: '/accounts', items: data.accounts }),
    'GET /api/v1/accounts/usage': () => json(200, data.usage),
    'GET /api/v1/plugin': () => json(200, data.plugin),
    'GET /api/v1/boards': () => json(200, { items: data.boards }),
    'GET /api/v1/themes': () => json(200, { active: data.active, items: [] }),
    ...saved.routes,
    ...routes,
  });
  return { api, data, saved };
}
