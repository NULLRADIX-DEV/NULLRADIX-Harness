import { describe, expect, it } from 'vitest';
import { INTERFACE_DEFAULTS } from '../../shared/lib/interfaceSettings';
import { pluginAccount, pluginStatus } from '../../test/setupServer';
import { shouldPromptPlugin, type PluginPromptInput } from './pluginPromptRule';

// The guide is hidden and an account lacks the plugin: the one case that prompts.
function prompting(changes: Partial<PluginPromptInput> = {}): PluginPromptInput {
  return {
    settings: { ...INTERFACE_DEFAULTS, setupDismissed: true },
    plugin: pluginStatus(pluginAccount()),
    later: false,
    pathname: '/board',
    pluginStep: 'open',
    ...changes,
  };
}

describe('shouldPromptPlugin', () => {
  it('prompts for an account without the plugin and for an outdated one', () => {
    expect(shouldPromptPlugin(prompting())).toBe(true);
    const old = pluginAccount({ state: 'outdated', installedVersion: '0.8.0' });
    expect(shouldPromptPlugin(prompting({ plugin: pluginStatus(old) }))).toBe(true);
  });

  it('prompts when only one of several accounts is behind', () => {
    const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
    const other = pluginAccount({ name: 'Other', folder: '/accounts/other' });
    expect(shouldPromptPlugin(prompting({ plugin: pluginStatus(current, other) }))).toBe(true);
  });

  it('stays quiet when every account is current', () => {
    const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
    expect(shouldPromptPlugin(prompting({ plugin: pluginStatus(current) }))).toBe(false);
  });

  it('stays quiet without a usable account, as nothing can be installed there', () => {
    expect(shouldPromptPlugin(prompting({ plugin: pluginStatus() }))).toBe(false);
    const broken = pluginAccount({ state: 'failed', problem: 'the folder is not usable' });
    expect(shouldPromptPlugin(prompting({ plugin: pluginStatus(broken) }))).toBe(false);
  });

  it('waits for the settings and the plugin state', () => {
    expect(shouldPromptPlugin(prompting({ settings: undefined }))).toBe(false);
    expect(shouldPromptPlugin(prompting({ plugin: undefined }))).toBe(false);
  });

  it('stays quiet after Do not ask again', () => {
    const settings = { ...INTERFACE_DEFAULTS, setupDismissed: true, pluginPromptDismissed: true };
    expect(shouldPromptPlugin(prompting({ settings }))).toBe(false);
  });

  it('stays quiet after Not now in this tab session', () => {
    expect(shouldPromptPlugin(prompting({ later: true }))).toBe(false);
  });

  it('stays quiet on the get started page, which has its own plugin step', () => {
    expect(shouldPromptPlugin(prompting({ pathname: '/setup' }))).toBe(false);
    expect(shouldPromptPlugin(prompting({ pathname: '/setup/' }))).toBe(false);
    expect(shouldPromptPlugin(prompting({ pathname: '/settings' }))).toBe(true);
  });

  describe('while the guide is shown', () => {
    const shown = { ...INTERFACE_DEFAULTS, setupDismissed: false };

    it('leaves the plugin to the guide while its plugin step is open', () => {
      expect(shouldPromptPlugin(prompting({ settings: shown, pluginStep: 'open' }))).toBe(false);
      expect(shouldPromptPlugin(prompting({ settings: shown, pluginStep: undefined }))).toBe(false);
      expect(shouldPromptPlugin(prompting({ settings: shown, pluginStep: 'loading' }))).toBe(false);
    });

    it('prompts once the guide skipped its plugin step', () => {
      expect(shouldPromptPlugin(prompting({ settings: shown, pluginStep: 'skipped' }))).toBe(true);
    });

    it('prompts once the guide counts its plugin step done', () => {
      expect(shouldPromptPlugin(prompting({ settings: shown, pluginStep: 'done' }))).toBe(true);
    });
  });
});
