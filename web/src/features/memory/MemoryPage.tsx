import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { COUNT_CAP, formatCount } from '../../app/layout/navCounts';
import { Badge } from '../../shared/ui/Badge';
import { IconButton } from '../../shared/ui/IconButton';
import { Tabs, type TabItem } from '../../shared/ui/Tabs';
import { projectsQuery } from '../projects/queries';
import { CreateMemoryDialog } from './CreateMemoryDialog';
import type { MemoryDraft } from './draft';
import { NO_FILTER, STATES, STATE_LABELS, type MemoryFilter } from './filter';
import { MemoryAreas } from './MemoryAreas';
import { MemoryDetail } from './MemoryDetail';
import { MemoryFilters } from './MemoryFilters';
import { MemoryList } from './MemoryList';
import { proposedQuery, type MemoryState } from './queries';
import { useMemoryRoute } from './route';
import './memory.css';

// Memory for the prompts of runs: an area per General and project, filters, list and open entry.
export function MemoryPage() {
  const { filter, setFilter, entryId, openEntry } = useMemoryRoute();
  const [creating, setCreating] = useState(false);
  const projects = useQuery(projectsQuery());
  const proposed = useQuery(proposedQuery());
  const waiting = proposed.data ?? 0;
  const projectId = projects.data?.find((project) => project.key === filter.project)?.id;
  // a new entry starts in the scope of the area the person is in
  const initial: Partial<MemoryDraft> =
    filter.project === '' || projectId === undefined
      ? { scope: 'global' }
      : filter.board === ''
        ? { scope: 'project', projectId }
        : { scope: 'board', projectId, boardId: filter.board };
  const canCreate = filter.project === '' || projectId !== undefined;
  const tabs: TabItem<MemoryState>[] = STATES.map((state) => ({
    id: state,
    label:
      state === 'proposed' && waiting > 0 ? (
        <>
          {STATE_LABELS[state]}{' '}
          <Badge size="sm" tone="accent">
            {waiting > COUNT_CAP ? formatCount(waiting) : waiting}
          </Badge>
        </>
      ) : (
        STATE_LABELS[state]
      ),
  }));
  // another area closes the entry of the one before
  function chooseArea(project: string) {
    const next: MemoryFilter = { ...filter, project, board: '' };
    openEntry(null, next);
  }
  return (
    <div className="page mem-page">
      <div className="mem-head">
        <h1 className="page-title">Memory</h1>
        <IconButton
          icon="add"
          label="New entry"
          type="button"
          variant="primary"
          disabled={!canCreate}
          onClick={() => {
            setCreating(true);
          }}
        />
      </div>
      <div className="mem-body">
        <MemoryAreas project={filter.project} onChoose={chooseArea} />
        <div className="mem-main">
          <MemoryFilters filter={filter} onChange={setFilter} />
          <div className={entryId === null ? 'mem-layout' : 'mem-layout has-detail'}>
            <section className="mem-list" aria-label="Memory list">
              <Tabs
                label="State"
                tabs={tabs}
                value={filter.state}
                onChange={(state) => {
                  setFilter({ ...filter, state });
                }}
                panelClassName="mem-list-panel"
              >
                <MemoryList filter={filter} selectedId={entryId} onOpen={openEntry} />
              </Tabs>
            </section>
            {entryId !== null && (
              <MemoryDetail
                key={entryId}
                id={entryId}
                onClose={() => {
                  openEntry(null);
                }}
              />
            )}
          </div>
        </div>
      </div>
      {creating && (
        <CreateMemoryDialog
          initial={initial}
          onClose={() => {
            setCreating(false);
          }}
          onCreated={(memory) => {
            setCreating(false);
            // the area of the new entry, with nothing filtered out
            openEntry(memory.id, { ...NO_FILTER, project: memory.projectKey ?? '' });
          }}
        />
      )}
    </div>
  );
}
