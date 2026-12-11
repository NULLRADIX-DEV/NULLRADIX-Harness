import { useQueryClient } from '@tanstack/react-query';
import { useEffect, useEffectEvent, type ReactNode } from 'react';
import { ChangeStreamConnection } from './connection';
import { setConnectionState, setRetryHandler } from './connectionState';
import { publishNotice } from './notices';
import type { ChangeRegistry } from './registry';

export function ChangeStream({
  enabled,
  registry,
  onError,
  children,
}: {
  enabled: boolean;
  registry: ChangeRegistry;
  onError?: () => void;
  children: ReactNode;
}) {
  const queryClient = useQueryClient();
  const reportError = useEffectEvent(() => {
    onError?.();
  });

  useEffect(() => {
    if (!enabled) return;
    const connection = new ChangeStreamConnection({
      queryClient,
      registry,
      onError: () => {
        reportError();
      },
      onState: setConnectionState,
      onNotice: publishNotice,
    });
    setRetryHandler(() => {
      connection.retry();
    });
    connection.open();
    return () => {
      connection.close();
      setRetryHandler(null);
      setConnectionState('connecting');
    };
  }, [enabled, queryClient, registry]);

  return children;
}
