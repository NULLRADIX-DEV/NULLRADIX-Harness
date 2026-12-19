import type { ComponentType } from 'react';
import { hasEveryWord, queryWords } from '../../shared/lib/words';
import { AccountsSection } from '../accounts/AccountsSection';
import { BackupsSection } from '../backups/BackupsSection';
import { BACKUP_LABEL } from '../backups/labels';
import { ACCOUNT_LABEL } from '../accounts/labels';
import { CustomizationsSection } from '../customizations/CustomizationsSection';
import { CUSTOMIZATION_LABEL } from '../customizations/labels';
import { DispatcherSection } from '../dispatcher/DispatcherSection';
import { DISPATCHER_PAGES } from '../dispatcher/pages';
import {
  CHANNEL_NAME,
  CHANNEL_TEXT,
  NOTIFICATION_EVENT_LABEL,
  NOTIFICATION_TEXT,
  NOTIFICATIONS_LABEL,
} from '../notifications/labels';
import { NotificationsSection } from '../notifications/NotificationsSection';
import { MEMORY_SOURCE_LABEL } from '../memory/sources/labels';
import { MEMORY_BACKUP_LABEL } from '../memory/backup/labels';
import { MemoryBackupSection } from '../memory/backup/MemoryBackupSection';
import { MemorySourcesSection } from '../memory/sources/MemorySourcesSection';
import { PROJECT_LABEL } from '../projects/labels';
import { ProjectsSection } from '../projects/ProjectsSection';
import { SNIPPET_LABEL } from '../snippets/labels';
import { SnippetsSection } from '../snippets/SnippetsSection';
import {
  TEMPLATE_FIELD,
  TEMPLATE_LABEL,
  TEMPLATE_NEW,
  TEMPLATE_PROJECT,
  TEMPLATE_RESTORE,
} from '../templates/labels';
import { TemplatesSection } from '../templates/TemplatesSection';
import { STEP_UP_CODE_LABEL, STEP_UP_LABEL } from '../stepUp/labels';
import { TEAM_FIELD, TEAM_KEYWORDS, TEAM_LABEL, TEAM_TEXT } from '../teamTemplates/labels';
import { TeamsSection } from '../teamTemplates/TeamsSection';
import { CatalogSection } from '../themes/CatalogSection';
import { THEME_LABEL } from '../themes/labels';
import { ThemesSection } from '../themes/ThemesSection';
import { AppearanceSection } from './AppearanceSection';
import { GeneralSection } from './GeneralSection';
import { DOCUMENT_ICON } from './icons';
import { InterfaceSection } from './InterfaceSection';
import { GENERAL_LABEL, INTERFACE_LABEL, PLUGIN_LABEL, USAGE_LABEL } from './labels';
import { PluginSection } from './PluginSection';
import { SecuritySection } from './SecuritySection';
import { UsageSection } from './UsageSection';

export interface SettingsGroup {
  id: string;
  title: string;
}

export interface SettingsSubPage {
  id: string;
  label: string;
  hint: string;
  // path of a 24px line icon in the navigation
  icon: string;
  keywords: readonly string[];
}

export interface SettingsSectionDef {
  // doubles as the address hash: /settings#dispatcher
  id: string;
  group: string;
  title: string;
  hint: string;
  // path of a 24px line icon in the navigation
  icon: string;
  // words of the settings inside, for the filter
  keywords: readonly string[];
  // address /settings#<id>/<sub>; the first one opens without a sub-page
  subs?: readonly SettingsSubPage[];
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
export const SECTIONS: readonly [SettingsSectionDef, ...SettingsSectionDef[]] = [
  {
    id: 'general',
    group: 'app',
    title: 'General',
    hint: 'Start NULLRADIX when you log in, and the get started guide.',
    icon: 'M12 3v9M6.3 6.8a8 8 0 1 0 11.4 0',
    keywords: Object.values(GENERAL_LABEL),
    Component: GeneralSection,
  },
  {
    id: 'appearance',
    group: 'app',
    title: 'Appearance',
    hint: 'Light, dark or installed themes, and whether Claude shares the look.',
    icon: 'M12 3a9 9 0 1 0 0 18c1.5 0 2-1 2-2 0-1.5-1-1.5-1-3 0-1 1-2 2.5-2H18a3 3 0 0 0 3-3c0-4.4-4-8-9-8z',
    keywords: [THEME_LABEL.choice, THEME_LABEL.claude, THEME_LABEL.claudeSwitch],
    Component: AppearanceSection,
  },
  {
    id: 'interface',
    group: 'app',
    title: 'Interface',
    hint: 'Density, text size, hidden board columns, the archive of done tickets and the sidebar hover.',
    icon: 'M4 5h16v14H4zM4 10h16M10 10v9',
    keywords: [
      ...Object.values(INTERFACE_LABEL),
      'Comfortable',
      'Compact',
      'Look',
      'Cards',
      'Done column',
      'Board',
      'Sidebar',
      'Pill',
    ],
    Component: InterfaceSection,
  },
  {
    id: 'notifications',
    group: 'app',
    title: NOTIFICATIONS_LABEL,
    hint: 'Desktop, browser and phone notices',
    icon: 'M6 9a6 6 0 0 1 12 0c0 7 3 8 3 8H3s3-1 3-8M10 21a2 2 0 0 0 4 0',
    keywords: [
      ...Object.values(NOTIFICATION_TEXT),
      ...Object.values(NOTIFICATION_EVENT_LABEL),
      ...Object.values(CHANNEL_TEXT),
      ...Object.values(CHANNEL_NAME),
      'notification',
      'toast',
      'ntfy',
      'telegram',
      'discord',
      'quiet',
    ],
    Component: NotificationsSection,
  },
  {
    id: 'themes',
    group: 'app',
    title: 'Themes',
    hint: 'Installed theme packages and the catalogs to get more.',
    icon: 'M4 7h16M4 12h16M4 17h10',
    keywords: [
      THEME_LABEL.installed,
      THEME_LABEL.installPackage,
      THEME_LABEL.packageFile,
      THEME_LABEL.catalog,
      THEME_LABEL.addSource,
      THEME_LABEL.sourceAddress,
      THEME_LABEL.publicKey,
      THEME_LABEL.available,
    ],
    Component: Themes,
  },
  {
    id: 'snippets',
    group: 'app',
    title: 'CSS snippets',
    hint: 'Your own CSS styles on top of the theme.',
    icon: 'M8 7l-5 5 5 5M16 7l5 5-5 5',
    keywords: Object.values(SNIPPET_LABEL),
    Component: SnippetsSection,
  },
  {
    id: 'projects',
    group: 'workspace',
    title: 'Projects',
    hint: 'The projects that own your boards.',
    icon: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
    keywords: Object.values(PROJECT_LABEL),
    Component: ProjectsSection,
  },
  {
    id: 'ticket-templates',
    group: 'workspace',
    title: 'Ticket templates',
    hint: 'Prefilled tickets per project',
    icon: DOCUMENT_ICON,
    keywords: [
      TEMPLATE_LABEL,
      TEMPLATE_NEW,
      TEMPLATE_RESTORE,
      TEMPLATE_PROJECT,
      ...Object.values(TEMPLATE_FIELD),
      'template',
      'bug',
      'feature',
      'refactor',
      'acceptance',
    ],
    Component: TemplatesSection,
  },
  {
    id: 'accounts',
    group: 'workspace',
    title: 'Accounts',
    hint: 'Claude logins that runs can use.',
    icon: 'M16 20v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2M10 10a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM20 20v-2a4 4 0 0 0-3-3.9',
    keywords: Object.values(ACCOUNT_LABEL),
    Component: AccountsSection,
  },
  {
    id: 'usage',
    group: 'workspace',
    title: 'Usage',
    hint: 'Read the Claude usage limits, after you have read the warning.',
    icon: 'M4 18a8 8 0 1 1 16 0M12 18l4-6',
    keywords: [...Object.values(USAGE_LABEL), 'Limits', 'Anthropic', 'Claude login', 'Token'],
    Component: UsageSection,
  },
  {
    id: 'plugin',
    group: 'workspace',
    title: 'Claude plugin',
    hint: 'Install or repair the NULLRADIX plugin in the Claude folders of your accounts.',
    icon: 'M9 3v4M15 3v4M7 7h10v4a5 5 0 0 1-10 0zM12 16v5',
    keywords: [
      ...Object.values(PLUGIN_LABEL),
      'Claude Code',
      'hooks',
      'marketplace',
      STEP_UP_LABEL,
      STEP_UP_CODE_LABEL,
    ],
    Component: PluginSection,
  },
  {
    id: 'backups',
    group: 'workspace',
    title: 'Backups',
    hint: 'Copies of the database on a schedule, and the restore of one.',
    icon: 'M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3zM4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3',
    keywords: Object.values(BACKUP_LABEL),
    Component: BackupsSection,
  },
  {
    id: 'memory-sources',
    group: 'workspace',
    title: 'Memory sources',
    hint: 'Files and folders that become memory entries, and the Markdown export and import.',
    icon: 'M4 5h16M4 12h10M4 19h16M18 9l3 3-3 3',
    keywords: Object.values(MEMORY_SOURCE_LABEL),
    Component: MemorySourcesSection,
  },
  {
    id: 'memory-backup',
    group: 'workspace',
    title: 'Memory backup',
    hint: 'Memory as Markdown files in a git repository, committed after changes.',
    icon: 'M6 3v12M18 9a3 3 0 100-6 3 3 0 000 6zM6 21a3 3 0 100-6 3 3 0 000 6zM18 9a9 9 0 01-9 9',
    keywords: Object.values(MEMORY_BACKUP_LABEL),
    Component: MemoryBackupSection,
  },
  {
    id: 'customizations',
    group: 'workspace',
    title: 'Customizations',
    hint: 'Your own skills and output styles for Claude.',
    icon: 'M4 7h10M18 7h2M4 17h2M10 17h10M14 4v6M8 14v6',
    keywords: Object.values(CUSTOMIZATION_LABEL),
    Component: CustomizationsSection,
  },
  {
    id: 'dispatcher',
    group: 'agents',
    title: 'Dispatcher',
    hint: 'Takes ready tickets of your boards and lets Claude work on them in their own worktrees.',
    icon: 'M4 12l16-8-6 16-3-7z',
    keywords: DISPATCHER_PAGES.flatMap((page) => page.texts),
    subs: DISPATCHER_PAGES.map(({ id, label, hint, icon, texts }) => ({
      id,
      label,
      hint,
      icon,
      keywords: texts,
    })),
    Component: DispatcherSection,
  },
  {
    id: 'teams',
    group: 'agents',
    title: TEAM_LABEL,
    hint: 'Team templates and whether tickets get a team by default.',
    icon: 'M12 3.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5zM5 15.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5zM19 15.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5zM12 8.5v3.5M12 12l-5.5 3.7M12 12l5.5 3.7',
    keywords: [
      ...Object.values(TEAM_TEXT),
      ...Object.values(TEAM_FIELD),
      ...TEAM_KEYWORDS,
      'Inherit',
      'Global',
      'Shadows',
    ],
    Component: TeamsSection,
  },
  {
    id: 'security',
    group: 'agents',
    title: 'Security',
    hint: 'Confirmation before commands change.',
    icon: 'M12 3l8 3v6c0 4.5-3.4 8.3-8 9-4.6-.7-8-4.5-8-9V6zM9 12l2 2 4-4',
    keywords: [STEP_UP_LABEL, STEP_UP_CODE_LABEL],
    Component: SecuritySection,
  },
];

export interface ShownSection {
  section: SettingsSectionDef;
  // sub-page of the section; the first one when the address names none
  sub: string | undefined;
}

// The section an address hash names, or null for any other hash such as a confirmation link.
export function sectionOfHash(hash: string): ShownSection | null {
  let text = hash.startsWith('#') ? hash.slice(1) : hash;
  try {
    text = decodeURIComponent(text);
  } catch {
    return null;
  }
  const [id, sub] = text.split('/');
  const section = SECTIONS.find((candidate) => candidate.id === id);
  if (!section) return null;
  const first = section.subs?.[0]?.id;
  const known = section.subs?.some((candidate) => candidate.id === sub) === true;
  return { section, sub: known ? sub : first };
}

// The lowercase text the filter and the command palette look for words in.
export function subPageText(sub: SettingsSubPage): string {
  return [sub.label, sub.hint, ...sub.keywords].join(' ').toLowerCase();
}

export function sectionText(section: SettingsSectionDef): string {
  return [
    section.title,
    section.hint,
    ...section.keywords,
    ...(section.subs ?? []).map((sub) => `${sub.label} ${sub.hint}`),
  ]
    .join(' ')
    .toLowerCase();
}

export function subPageMatches(sub: SettingsSubPage, query: string): boolean {
  return hasEveryWord(subPageText(sub), queryWords(query));
}

export function sectionMatches(section: SettingsSectionDef, query: string): boolean {
  return hasEveryWord(sectionText(section), queryWords(query));
}

// The sub-page holding the match, or none when the words are spread over several pages.
export function subPageOfMatch(section: SettingsSectionDef, query: string): string | undefined {
  return section.subs?.find((sub) => subPageMatches(sub, query))?.id;
}
