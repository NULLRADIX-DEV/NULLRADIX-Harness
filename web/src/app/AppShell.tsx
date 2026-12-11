import { useQuery, useQueryClient } from '@tanstack/react-query';
import { BrowserNotices } from '../features/notifications/BrowserNotices';
import { GlobalShortcuts } from '../features/palette/GlobalShortcuts';
import { SessionRequired } from '../features/session/SessionRequired';
import { PluginPrompt } from '../features/setup/PluginPrompt';
import { DraftReadyToasts } from '../features/ticketDrafts/DraftReadyToasts';
import { SnippetsStylesheet } from '../features/snippets/SnippetsStylesheet';
import { recheckSession, sessionQuery } from '../features/session/queries';
import { ChangeStream } from '../shared/live/ChangeStream';
import { InterfaceSync } from './InterfaceSync';
import { AppLayout } from './layout/AppLayout';
import { liveRegistry } from './liveRegistry';

export function AppShell() {
  const queryClient = useQueryClient();
  const session = useQuery(sessionQuery());
  if (session.data === null) return <SessionRequired />;
  return (
    <ChangeStream
      // A failed recheck keeps the last session, so the stream can report the outage
      enabled={session.data !== undefined}
      registry={liveRegistry}
      // EventSource hides the status; an expired session shows up as a stream error
      onError={() => void recheckSession(queryClient)}
    >
      <>
        <InterfaceSync />
        <SnippetsStylesheet />
        <GlobalShortcuts />
        <BrowserNotices />
        <DraftReadyToasts />
        <AppLayout />
        <PluginPrompt />
      </>
    </ChangeStream>
  );
}
