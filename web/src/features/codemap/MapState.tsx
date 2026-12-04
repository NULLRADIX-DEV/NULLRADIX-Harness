import { Alert } from '../../shared/ui/Alert';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { count } from './parts';
import type { CodeIndex } from './queries';

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

const LABELS: Readonly<Record<CodeIndex['state'], string>> = {
  missing: 'Not built yet',
  idle: 'Ready',
  indexing: 'Indexing',
  failed: 'Failed',
};

const TONES: Readonly<Record<CodeIndex['state'], BadgeTone>> = {
  missing: 'waiting',
  idle: 'ok',
  indexing: 'accent',
  failed: 'danger',
};

export function stateLabel(state: CodeIndex['state']): string {
  return LABELS[state];
}

// The state of one repository's map with the action that builds it again.
export function MapState({
  map,
  busy,
  problem,
  onIndex,
}: {
  map: CodeIndex;
  // an indexing was asked for and has not been seen yet
  busy: boolean;
  problem: string | null;
  onIndex: () => void;
}) {
  const building = map.state === 'indexing' || busy;
  return (
    <div className="cm-state">
      <div className="cm-state-line">
        <Badge tone={TONES[map.state]}>{LABELS[map.state]}</Badge>
        {map.state !== 'missing' && (
          <span className="cm-facts">
            {count(map.files, 'file')}, {count(map.symbols, 'symbol')},{' '}
            {count(map.edges, 'reference')}
            {map.skipped > 0 ? `, ${count(map.skipped, 'file')} left out` : ''}
          </span>
        )}
        {map.commit != null && (
          <span className="cm-facts" title={map.commit}>
            at {map.commit.slice(0, 8)}
          </span>
        )}
        {map.indexedAt != null && (
          <span className="cm-facts">indexed {TIME.format(new Date(map.indexedAt))}</span>
        )}
        <Button type="button" variant="secondary" disabled={building} onClick={onIndex}>
          {building ? 'Indexing...' : 'Index now'}
        </Button>
      </div>
      {problem !== null && <Alert tone="danger" title={problem} />}
      {map.state === 'indexing' && map.files > 0 && (
        <Alert tone="info" title="The map is being rebuilt.">
          Answers may be old or incomplete until it is done.
        </Alert>
      )}
      {map.state === 'failed' && (
        <Alert tone="danger" title="The last indexing failed." onRetry={onIndex}>
          {map.lastError ?? 'No reason was kept.'}
          {map.files > 0 ? ' The answers below come from the map before.' : ''}
        </Alert>
      )}
    </div>
  );
}
