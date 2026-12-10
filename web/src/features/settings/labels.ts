// Texts of the general settings: shown there and found by the filter.
export const GENERAL_LABEL = {
  autostart: 'Start NULLRADIX when I log in',
  guide: 'Get started guide',
  showGuide: 'Show the get started guide',
} as const;

// Texts of the interface settings: shown there and found by the filter.
export const INTERFACE_LABEL = {
  density: 'Density',
  fontScale: 'Font size',
  hideNotNeeded: 'Hide the Not needed column',
  hideInPlanning: 'Hide the In planning column',
  archive: 'Archive done tickets',
  railHover: 'Collapsed sidebar under the pointer',
} as const;

// Texts of the usage settings: shown there and found by the filter.
export const USAGE_LABEL = {
  switch: 'Read Claude usage limits',
  understood: 'Understood, I want to read the usage limits.',
} as const;

// Texts of the Claude plugin settings: shown there and found by the filter.
export const PLUGIN_LABEL = {
  install: 'Install plugin',
  update: 'Update plugin',
  repair: 'Repair plugin',
  accounts: 'Accounts with the plugin',
} as const;
