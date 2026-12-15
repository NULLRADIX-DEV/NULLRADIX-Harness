// Texts of the account forms: shown there and found by the filter of the settings.
export const ACCOUNT_LABEL = {
  name: 'Name',
  add: 'Add account',
  kind: 'Account type',
  email: 'Email',
  existingFolder: 'Use an existing Claude folder',
  existingCodexFolder: 'Use an existing Codex folder',
  folder: 'Folder',
  deviceLogin: 'Log in with a device code',
  runToken: 'Run token',
  enabled: 'Enabled',
  fallback: 'Only as fallback',
} as const;

// The provider of an account, as the badge and the type field name it.
export const KIND_LABEL = {
  claude: 'Claude',
  codex: 'Codex',
  openrouter: 'OpenRouter',
} as const;

// Whose login page an account uses.
export const LOGIN_WITH = {
  claude: 'Claude',
  codex: 'ChatGPT',
  openrouter: 'OpenRouter',
} as const;
