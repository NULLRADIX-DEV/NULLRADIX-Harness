import { useQuery } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { projectsQuery } from '../projects/queries';
import { sameKey } from './filter';
import { memoryCountsQuery, type MemoryState } from './queries';

function AreaCount({ count }: { count: number | null }) {
  return count === null ? null : <span className="mem-area-count">{count}</span>;
}

// The areas of the memory with their entry counts of `state`; the open one is `project`.
export function MemoryAreas({
  project,
  state,
  onChoose,
}: {
  // key of the open project, empty for General; null while no area is open, as in a search
  // over every area
  project: string | null;
  state: MemoryState;
  onChoose: (project: string) => void;
}) {
  const projects = useQuery(projectsQuery());
  const counts = useQuery(memoryCountsQuery(state)).data;
  // keys match without case; an area the daemon leaves out has 0, before its answer none shows
  const countOf = (key: string) =>
    counts === undefined
      ? null
      : ([...counts].find(([counted]) => sameKey(counted, key))?.[1] ?? 0);
  const open = (key: string) => project !== null && sameKey(project, key);
  return (
    <nav className="mem-areas" aria-label="Memory areas">
      <ul>
        <li>
          <button
            type="button"
            className={project === '' ? 'mem-area on' : 'mem-area'}
            aria-current={project === '' ? 'page' : undefined}
            onClick={() => {
              onChoose('');
            }}
          >
            <span className="mem-area-key">General</span>
            <AreaCount count={countOf('')} />
            <span className="mem-area-name">Applies everywhere</span>
          </button>
        </li>
        {(projects.data ?? []).map((entry) => (
          <li key={entry.id}>
            <button
              type="button"
              className={open(entry.key) ? 'mem-area on' : 'mem-area'}
              aria-current={open(entry.key) ? 'page' : undefined}
              onClick={() => {
                onChoose(entry.key);
              }}
            >
              <span className="mem-area-key">{entry.key}</span>
              <AreaCount count={countOf(entry.key)} />
              <span className="mem-area-name">{entry.name}</span>
            </button>
          </li>
        ))}
      </ul>
      {projects.status === 'pending' && (
        <SkeletonGroup label="projects">
          <Skeleton variant="block" height="36px" />
        </SkeletonGroup>
      )}
      {projects.status === 'error' && (
        <Alert
          tone="danger"
          title="Could not load the projects."
          onRetry={() => {
            void projects.refetch();
          }}
        />
      )}
    </nav>
  );
}
