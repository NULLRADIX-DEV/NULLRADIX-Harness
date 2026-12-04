import { useNow } from '../../shared/lib/useNow';
import { KIND_LABELS, formatElapsed, type ActiveWork } from './activeWork';
import './running.css';

// The only part that ticks, so a card renders again once a second at most here.
export function Elapsed({ since }: { since: number }) {
  const now = useNow(true);
  return <time className="running-elapsed">{formatElapsed(now - since)}</time>;
}

export function RunningRow({
  work,
  id,
  title,
}: {
  work: ActiveWork;
  id?: string;
  title?: string | undefined;
}) {
  return (
    <span className="running-row" id={id} title={title}>
      <span className="running-dot" aria-hidden="true" />
      <span className="running-kind">{KIND_LABELS[work.kind]}</span>
      <Elapsed since={work.startedAt} />
    </span>
  );
}
