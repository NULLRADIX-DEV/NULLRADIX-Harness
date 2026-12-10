import type { InterfaceSettings } from '../../shared/lib/interfaceSettings';
import type { PluginStatus } from '../../shared/query/plugin';
import type { StepState } from './steps';

// Set for this tab session when the person chose Not now.
export const PLUGIN_LATER_KEY = 'nullradix-plugin-prompt-later';

export interface PluginPromptInput {
  // none until the daemon has answered, so a stored "don't ask again" is never missed
  settings: InterfaceSettings | undefined;
  plugin: PluginStatus | undefined;
  // Not now was chosen in this tab session
  later: boolean;
  pathname: string;
  // the plugin step of the get started guide, none while it is not worked out
  pluginStep: StepState | undefined;
}

// The guide page covers the plugin itself.
export function onSetupPage(pathname: string): boolean {
  return pathname === '/setup' || pathname === '/setup/';
}

// Whether the prompt offers the plugin now.
export function shouldPromptPlugin(input: PluginPromptInput): boolean {
  const { settings, plugin, later, pathname, pluginStep } = input;
  if (settings === undefined || plugin === undefined) return false;
  if (settings.pluginPromptDismissed || later) return false;
  // the guide has its own plugin step
  if (onSetupPage(pathname)) return false;
  const covered = !settings.setupDismissed && pluginStep !== 'done' && pluginStep !== 'skipped';
  if (covered) return false;
  return plugin.accounts.some(
    (account) => account.state === 'not-installed' || account.state === 'outdated',
  );
}

export function readPluginLater(): boolean {
  try {
    return window.sessionStorage.getItem(PLUGIN_LATER_KEY) !== null;
  } catch {
    return false;
  }
}

export function rememberPluginLater(): void {
  try {
    window.sessionStorage.setItem(PLUGIN_LATER_KEY, '1');
  } catch {
    // the tab forgets the choice when it cannot keep it
  }
}
