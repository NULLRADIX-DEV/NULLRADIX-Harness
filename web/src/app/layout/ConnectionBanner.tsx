import { retryConnection, useConnectionState } from '../../shared/live/connectionState';

// Silent while live; an amber pill while reconnecting, a red one with Retry when offline.
export function ConnectionBanner() {
  const state = useConnectionState();
  return (
    <div className="conn-banner" aria-live="polite" data-testid="connection-banner">
      {state === 'reconnecting' && <span className="conn-pill reconnecting">Reconnecting...</span>}
      {state === 'offline' && (
        <span className="conn-pill offline">
          <span>Offline</span>
          <button type="button" className="conn-retry" onClick={retryConnection}>
            Retry
          </button>
        </span>
      )}
    </div>
  );
}
