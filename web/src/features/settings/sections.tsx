import type { ComponentType } from 'react';
import { AccountsSection } from '../accounts/AccountsSection';
import { CustomizationsSection } from '../customizations/CustomizationsSection';
import { DispatcherSection } from '../dispatcher/DispatcherSection';
import { ProjectsSection } from '../projects/ProjectsSection';
import { SnippetsSection } from '../snippets/SnippetsSection';
import { CatalogSection } from '../themes/CatalogSection';
import { ThemesSection } from '../themes/ThemesSection';
import { AppearanceSection } from './AppearanceSection';
import { AutostartSection } from './AutostartSection';
import { SecuritySection } from './SecuritySection';

export interface SettingsGroup {
  id: string;
  title: string;
}

export interface SettingsSectionDef {
  // doubles as the address hash: /settings#dispatcher
  id: string;
  group: string;
  title: string;
  hint: string;
  // words of the settings inside, for the filter
  keywords: readonly string[];
  Component: ComponentType;
}

export const GROUPS: readonly SettingsGroup[] = [
  { id: 'app', title: 'App' },
  { id: 'workspace', title: 'Workspace' },
  { id: 'agents', title: 'Agents and safety' },
];

function Themes() {
  return (
    <>
      <ThemesSection />
      <CatalogSection />
    </>
  );
}

// A new section is one entry here, in a group above; nothing else needs to know it.
export const SECTIONS: readonly SettingsSectionDef[] = [
  {
    id: 'general',
    group: 'app',
    title: 'General',
    hint: 'How NULLRADIX starts.',
    keywords: ['autostart', 'startup', 'login', 'boot'],
    Component: AutostartSection,
  },
  {
    id: 'appearance',
    group: 'app',
    title: 'Appearance',
    hint: 'The look of the app, and whether Claude shares it.',
    keywords: ['theme', 'dark', 'light', 'system', 'color', 'claude theme', 'reset'],
    Component: AppearanceSection,
  },
  {
    id: 'themes',
    group: 'app',
    title: 'Themes',
    hint: 'Installed theme packages and the catalogs to get more.',
    keywords: ['install', 'package', 'catalog', 'source', 'remove', 'code', 'verified'],
    Component: Themes,
  },
  {
    id: 'snippets',
    group: 'app',
    title: 'CSS snippets',
    hint: 'Your own styles on top of the theme.',
    keywords: ['css', 'style', 'stylesheet'],
    Component: SnippetsSection,
  },
  {
    id: 'projects',
    group: 'workspace',
    title: 'Projects',
    hint: 'The projects that own your boards.',
    keywords: ['project', 'key', 'board', 'create', 'rename', 'delete'],
    Component: ProjectsSection,
  },
  {
    id: 'accounts',
    group: 'workspace',
    title: 'Accounts',
    hint: 'Claude logins that runs can use.',
    keywords: ['account', 'login', 'token', 'subscription', 'usage', 'limit', 'folder'],
    Component: AccountsSection,
  },
  {
    id: 'customizations',
    group: 'workspace',
    title: 'Customizations',
    hint: 'Your own skills and output styles.',
    keywords: ['skill', 'output style', 'plugin'],
    Component: CustomizationsSection,
  },
  {
    id: 'dispatcher',
    group: 'agents',
    title: 'Dispatcher',
    hint: 'Takes ready tickets of your boards and lets Claude work on them in their own worktrees.',
    keywords: [
      'wip',
      'window',
      'schedule',
      'autopilot',
      'merge',
      'worktree',
      'profile',
      'model',
      'ladder',
      'rules',
      'research',
      'planning',
      'claude command',
      'prompt',
      'permission',
      'tools',
    ],
    Component: DispatcherSection,
  },
  {
    id: 'security',
    group: 'agents',
    title: 'Security',
    hint: 'Confirmation before commands change.',
    keywords: ['confirm', 'confirmation', 'step-up', 'code', 'command'],
    Component: SecuritySection,
  },
];

export function sectionMatches(section: SettingsSectionDef, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const haystack = [section.title, section.hint, ...section.keywords].join(' ').toLowerCase();
  return words.every((word) => haystack.includes(word));
}
