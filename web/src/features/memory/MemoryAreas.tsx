import { useQuery } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { projectsQuery } from '../projects/queries';
import { sameKey } from './filter';

// The areas of the memory: General, then one per project; the open one is `project`.
export function MemoryAreas({
  project,
  onChoose,
}: {
  // key of the open project, empty for General
  project: string;
  onChoose: (project: string) => void;
}) {
  const projects = useQuery(projectsQuery());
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
            <span className="mem-area-name">Applies everywhere</span>
          </button>
        </li>
        {(projects.data ?? []).map((entry) => (
          <li key={entry.id}>
            <button
              type="button"
              className={sameKey(project, entry.key) ? 'mem-area on' : 'mem-area'}
              aria-current={sameKey(project, entry.key) ? 'page' : undefined}
              onClick={() => {
                onChoose(entry.key);
              }}
            >
              <span className="mem-area-key">{entry.key}</span>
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
