import type { NavIconName } from '@nullradix/theme-sdk';
import type { ComponentType } from 'react';
import {
  BoardIcon,
  DashboardIcon,
  DocsIcon,
  GuideIcon,
  InboxIcon,
  MemoryIcon,
  QuestionsIcon,
  SessionsIcon,
  SettingsIcon,
  SetupIcon,
} from '../../shared/ui/icons';

export interface NavItem {
  id: NavIconName;
  path: string;
  label: string;
  Icon: ComponentType;
}

export const NAV_ITEMS: readonly NavItem[] = [
  { id: 'board', path: '/board', label: 'Board', Icon: BoardIcon },
  { id: 'inbox', path: '/inbox', label: 'Inbox', Icon: InboxIcon },
  { id: 'dashboard', path: '/dashboard', label: 'Dashboard', Icon: DashboardIcon },
  { id: 'questions', path: '/questions', label: 'Questions', Icon: QuestionsIcon },
  { id: 'memory', path: '/memory', label: 'Memory', Icon: MemoryIcon },
  { id: 'docs', path: '/docs', label: 'Docs', Icon: DocsIcon },
  { id: 'sessions', path: '/sessions', label: 'Sessions', Icon: SessionsIcon },
  { id: 'guide', path: '/guide', label: 'Guide', Icon: GuideIcon },
  { id: 'settings', path: '/settings', label: 'Settings', Icon: SettingsIcon },
];

// Shown only while the get started guide has steps to do; the link decides that itself.
export const SETUP_NAV_ITEM: NavItem = {
  id: 'setup',
  path: '/setup',
  label: 'Get started',
  Icon: SetupIcon,
};
