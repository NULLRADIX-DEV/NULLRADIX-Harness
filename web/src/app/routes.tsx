import { Navigate, type RouteObject } from 'react-router';
import { BoardPage } from '../features/board/BoardPage';
import { CostsPage } from '../features/costs/CostsPage';
import { DashboardPage } from '../features/dashboard/DashboardPage';
import { DocsPage } from '../features/docs/DocsPage';
import { GuidePage } from '../features/guide/GuidePage';
import { InboxPage } from '../features/inbox/InboxPage';
import { MemoryPage } from '../features/memory/MemoryPage';
import { OpenLinkPage } from '../features/open/OpenLinkPage';
import { QuestionsPage } from '../features/questions/QuestionsPage';
import { SearchPage } from '../features/search/SearchPage';
import { SessionDetailPage } from '../features/sessions/SessionDetailPage';
import { SessionsPage } from '../features/sessions/SessionsPage';
import { SettingsPage } from '../features/settings/SettingsPage';
import { SetupPage } from '../features/setup/SetupPage';
import { SetupRedirect } from '../features/setup/SetupRedirect';
import { AppShell } from './AppShell';
import { ThemePage } from './layout/ThemePage';

export const routes: RouteObject[] = [
  {
    path: '/',
    element: <AppShell />,
    children: [
      { index: true, element: <SetupRedirect /> },
      { path: 'board', element: <BoardPage /> },
      { path: 'inbox', element: <InboxPage /> },
      {
        path: 'dashboard',
        element: (
          <ThemePage name="dashboard">
            <DashboardPage />
          </ThemePage>
        ),
      },
      { path: 'costs', element: <CostsPage /> },
      { path: 'questions', element: <QuestionsPage /> },
      { path: 'memory', element: <MemoryPage /> },
      { path: 'docs', element: <DocsPage /> },
      { path: 'search', element: <SearchPage /> },
      { path: 'guide', element: <GuidePage /> },
      { path: 'sessions', element: <SessionsPage /> },
      { path: 'sessions/:sessionId', element: <SessionDetailPage /> },
      { path: 'settings', element: <SettingsPage /> },
      { path: 'setup', element: <SetupPage /> },
      { path: 'open/:kind/:id', element: <OpenLinkPage /> },
      { path: '*', element: <Navigate to="/board" replace /> },
    ],
  },
];
