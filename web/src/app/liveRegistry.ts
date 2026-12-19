import { accountsLive } from '../features/accounts/queries';
import { machinesLive } from '../features/boards/manage';
import { commitsLive } from '../features/board/commitQueries';
import { budgetsLive } from '../features/costs/budgetQueries';
import { costsLive } from '../features/costs/queries';
import { boardsLive } from '../features/boards/queries';
import { dispatcherLive } from '../features/dispatcher/queries';
import { progressLive } from '../features/docs/progress/queries';
import { docsLive } from '../features/docs/queries';
import { estimatesLive } from '../features/estimates/queries';
import { inboxLive } from '../features/inbox/queries';
import { knownValuesLive } from '../features/knownValues/queries';
import { memoryLive } from '../features/memory/queries';
import { notificationsLive } from '../features/notifications/queries';
import { notesLive } from '../features/notes/queries';
import { projectsLive } from '../features/projects/queries';
import { questionsLive } from '../features/questions/queries';
import { mergeLive } from '../features/merge/queries';
import { reviewLive } from '../features/review/queries';
import { runsLive } from '../features/runs/queries';
import { searchLive } from '../features/search/queries';
import { interfaceLive } from '../shared/lib/interfaceSettings';
import { catalogLive } from '../shared/query/themeCatalog';
import { themesLive } from '../shared/query/themes';
import { customizationsLive } from '../features/customizations/queries';
import { dependenciesLive } from '../features/dependencies/queries';
import { snippetsLive } from '../features/snippets/queries';
import { teamMessagesLive } from '../features/runs/teamQueries';
import { teamsLive } from '../features/teams/queries';
import { teamTemplatesLive } from '../features/teamTemplates/queries';
import { templatesLive } from '../features/templates/queries';
import { favoritesLive } from '../features/sessions/favoriteQueries';
import { sessionsLive } from '../features/sessions/queries';
import { stepUpLive } from '../features/stepUp/queries';
import { backupsLive } from '../features/backups/queries';
import { pluginLive } from '../shared/query/plugin';
import { memoryBackupLive } from '../features/memory/backup/queries';
import { memorySourcesLive } from '../features/memory/sources/queries';
import { ticketDraftsLive } from '../features/ticketDrafts/queries';
import { ticketsLive } from '../features/tickets/queries';
import { defineChangeRegistry } from '../shared/live/registry';

export const liveRegistry = defineChangeRegistry(
  projectsLive,
  accountsLive,
  dispatcherLive,
  boardsLive,
  machinesLive,
  ticketsLive,
  dependenciesLive,
  notesLive,
  questionsLive,
  memoryLive,
  inboxLive,
  knownValuesLive,
  runsLive,
  teamMessagesLive,
  mergeLive,
  commitsLive,
  reviewLive,
  sessionsLive,
  favoritesLive,
  themesLive,
  catalogLive,
  customizationsLive,
  snippetsLive,
  templatesLive,
  teamTemplatesLive,
  teamsLive,
  stepUpLive,
  interfaceLive,
  notificationsLive,
  backupsLive,
  pluginLive,
  memorySourcesLive,
  memoryBackupLive,
  docsLive,
  progressLive,
  searchLive,
  costsLive,
  budgetsLive,
  ticketDraftsLive,
  estimatesLive,
);
