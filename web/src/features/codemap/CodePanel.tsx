import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useRef, useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Segmented } from '../../shared/ui/Segmented';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { Tabs, type TabItem } from '../../shared/ui/Tabs';
import type { Project } from '../projects/queries';
import { DependenciesPanel } from './DependenciesPanel';
import { FolderMap } from './FolderMap';
import { MapState } from './MapState';
import { ModulesTab } from './ModulesTab';
import { OutlineTab } from './OutlineTab';
import { codeKeys, codeMapQuery, codeProblem, useIndexNow, type RepositoryMap } from './queries';
import { useCodeRoute, type CodeTab } from './route';
import { SearchTab } from './SearchTab';
import './codemap.css';

const TABS: readonly TabItem<CodeTab>[] = [
  { id: 'map', label: 'Map' },
  { id: 'modules', label: 'Folders' },
  { id: 'search', label: 'Search' },
  { id: 'outline', label: 'Outline' },
];

// How long the map is read again after an indexing was asked for, when nothing shows it began.
const WATCH_LIMIT_MS = 20_000;

// The code of a project: the state of the map of each repository and what it knows.
export function CodePanel({ project }: { project: Project }) {
  const route = useCodeRoute();
  const queryClient = useQueryClient();
  const [watching, setWatching] = useState(false);
  const state = useQuery(codeMapQuery(project.id, watching));
  const index = useIndexNow(project.id);
  const repositories = state.data?.repositories;
  const entry: RepositoryMap | undefined =
    repositories?.find((candidate) => candidate.repository.name === route.repository) ??
    repositories?.[0];
  const name = entry?.repository.name ?? '';
  const indexedAt = entry?.map.indexedAt ?? null;
  const lastError = entry?.map.lastError ?? null;
  const mapState = entry?.map.state;
  // what the map showed when an indexing was asked for
  const asked = useRef<{
    state: string | undefined;
    indexedAt: number | null;
    lastError: string | null;
  } | null>(null);

  // a map built again makes every answer read from it old; another repository is no such case
  const seen = useRef<{ name: string; indexedAt: number | null } | null>(null);
  useEffect(() => {
    const before = seen.current;
    if (before !== null && before.name === name && before.indexedAt !== indexedAt) {
      void queryClient.invalidateQueries({ queryKey: codeKeys.data(project.id) });
    }
    seen.current = { name, indexedAt };
  }, [name, indexedAt, project.id, queryClient]);

  // the map is read often after an indexing was asked for, until it shows a result or time is up
  useEffect(() => {
    if (!watching) return undefined;
    // a failed map that still shows what it showed before the request is not the answer to it
    const before = asked.current;
    const changed =
      before === null ||
      before.state !== mapState ||
      before.indexedAt !== indexedAt ||
      before.lastError !== lastError;
    const done =
      (mapState === 'failed' && changed) ||
      (mapState === 'idle' && before !== null && before.indexedAt !== indexedAt);
    if (done) {
      setWatching(false);
      return undefined;
    }
    const timer = setTimeout(() => {
      setWatching(false);
    }, WATCH_LIMIT_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [watching, mapState, indexedAt, lastError]);

  function indexNow() {
    asked.current = { state: mapState, indexedAt, lastError };
    index.mutate(undefined, {
      onSuccess: () => {
        setWatching(true);
        void queryClient.invalidateQueries({ queryKey: codeKeys.state(project.id) });
      },
    });
  }

  if (state.status === 'pending') {
    return (
      <SkeletonGroup label="the code map" className="skeleton-stack">
        <Skeleton variant="block" height="56px" />
        <Skeleton variant="block" height="160px" />
      </SkeletonGroup>
    );
  }
  if (state.status === 'error') {
    if (state.error instanceof ApiProblemError && state.error.code === 'code-repository-missing') {
      return (
        <EmptyState
          title="This project has no repository."
          hint="Point a board of the project to a repository to map its code."
        />
      );
    }
    return (
      <Alert
        tone="danger"
        title={codeProblem(state.error, 'Could not load the code map.') ?? ''}
        onRetry={() => {
          void state.refetch();
        }}
      />
    );
  }
  if (entry === undefined) {
    return <EmptyState title="This project has no repository." />;
  }
  const problem = index.isError ? codeProblem(index.error, 'Could not ask for an indexing.') : null;
  const header = (
    <>
      {state.data.repositories.length > 1 && (
        <Segmented
          label="Repository"
          value={name}
          options={state.data.repositories.map((candidate) => ({
            value: candidate.repository.name,
            label: candidate.repository.name,
          }))}
          onChange={(next) => {
            route.set({ repository: next, path: '', symbol: '', query: '' });
          }}
        />
      )}
      {state.data.omitted > 0 && (
        <Alert
          tone="info"
          title={`${String(state.data.omitted)} more repositories are not shown.`}
        />
      )}
      <MapState
        map={entry.map}
        busy={index.isPending || watching}
        problem={problem}
        onIndex={indexNow}
      />
    </>
  );
  if (entry.map.state === 'missing') {
    return (
      <div className="cm-panel">
        {header}
        <EmptyState
          title="The code map is not built yet."
          hint="NULLRADIX maps a repository after the daemon starts and when it is added. You can start it now."
          action={
            <Button
              type="button"
              variant="primary"
              disabled={index.isPending || watching}
              onClick={indexNow}
            >
              Index now
            </Button>
          }
        />
      </div>
    );
  }
  const projectId = project.id;
  return (
    <div className="cm-panel">
      {header}
      <div className={route.symbol === '' ? 'cm-layout' : 'cm-layout has-detail'}>
        <section className="cm-main" aria-label="Code">
          <Tabs
            label="Code view"
            tabs={TABS}
            value={route.tab}
            onChange={(tab) => {
              route.set({ tab });
            }}
            panelClassName="cm-tab-panel"
          >
            {route.tab === 'map' && (
              <FolderMap
                projectId={projectId}
                repository={name}
                onOpenFolder={(folder) => {
                  route.set({ tab: 'outline', path: folder });
                }}
              />
            )}
            {route.tab === 'modules' && (
              <ModulesTab
                projectId={projectId}
                repository={name}
                onOpenFolder={(folder) => {
                  route.set({ tab: 'outline', path: folder });
                }}
              />
            )}
            {route.tab === 'search' && (
              <SearchTab
                projectId={projectId}
                repository={name}
                query={route.query}
                selected={route.symbol}
                onQuery={(query) => {
                  route.set({ query });
                }}
                onSelect={(symbol) => {
                  route.set({ symbol });
                }}
              />
            )}
            {route.tab === 'outline' && (
              <OutlineTab
                projectId={projectId}
                repository={name}
                path={route.path}
                selected={route.symbol}
                onPath={(path) => {
                  route.set({ path });
                }}
                onSelect={(symbol) => {
                  route.set({ symbol });
                }}
              />
            )}
          </Tabs>
        </section>
        {route.symbol !== '' && (
          <DependenciesPanel
            key={`${name}:${route.symbol}:${route.pick}`}
            projectId={projectId}
            repository={name}
            symbol={route.symbol}
            pick={route.pick}
            onSelect={(symbol, id) => {
              route.set({ symbol, pick: id === undefined ? '' : String(id) });
            }}
            onClose={() => {
              route.set({ symbol: '' });
            }}
          />
        )}
      </div>
    </div>
  );
}
