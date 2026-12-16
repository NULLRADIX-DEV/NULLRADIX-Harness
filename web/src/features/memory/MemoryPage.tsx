import { useQuery } from '@tanstack/react-query';
import { useEffect, useEffectEvent, useRef, useState, type KeyboardEvent } from 'react';
import { COUNT_CAP, formatCount } from '../../app/layout/navCounts';
import { Badge } from '../../shared/ui/Badge';
import { IconButton } from '../../shared/ui/IconButton';
import { Tabs, type TabItem } from '../../shared/ui/Tabs';
import { CodePanel } from '../codemap/CodePanel';
import { ContextPanel } from './context/ContextPanel';
import { DuplicatesPanel } from './duplicates/DuplicatesPanel';
import { GapsPanel } from './usage/GapsPanel';
import { UpkeepPanel } from './upkeep/UpkeepPanel';
import { Segmented, type SegmentedOption } from '../../shared/ui/Segmented';
import { projectsQuery } from '../projects/queries';
import { CreateMemoryDialog } from './CreateMemoryDialog';
import type { MemoryDraft } from './draft';
import {
  NO_FILTER,
  STATES,
  STATE_LABELS,
  sameKey,
  searchesAllAreas,
  type MemoryFilter,
} from './filter';
import { MemoryAreas } from './MemoryAreas';
import { MemoryDetail } from './MemoryDetail';
import { MemoryFilters } from './MemoryFilters';
import { MemoryGraph } from './MemoryGraph';
import { MemoryJournal } from './MemoryJournal';
import { MemoryList } from './MemoryList';
import { proposedInQuery, type MemoryState } from './queries';
import { useMemoryRoute, type MemoryView } from './route';
import './memory.css';

// Memory for the prompts of runs: an area per General and project, filters, list and open entry.
const VIEWS: readonly SegmentedOption<MemoryView>[] = [
  { value: 'entries', label: 'Entries' },
  { value: 'graph', label: 'Graph' },
];
// duplicates and upkeep are no project's, so they sit in General; gaps show there for every area
const VIEWS_OF_GENERAL: readonly SegmentedOption<MemoryView>[] = [
  ...VIEWS,
  { value: 'gaps', label: 'Gaps' },
  { value: 'duplicates', label: 'Duplicates' },
  { value: 'upkeep', label: 'Upkeep' },
];
// only a project has a code map, a journal and a context; its gaps are the searches in its areas
const VIEWS_OF_PROJECT: readonly SegmentedOption<MemoryView>[] = [
  ...VIEWS,
  { value: 'gaps', label: 'Gaps' },
  { value: 'journal', label: 'Journal' },
  { value: 'code', label: 'Code' },
  { value: 'context', label: 'Context' },
];

const ARROW_STEPS: Readonly<Record<string, number>> = { ArrowUp: -1, ArrowDown: 1 };

// A field that takes typed text: Escape there is not meant for the page.
function isTextEntry(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))
  );
}

export function MemoryPage() {
  const { view, setView, filter, setFilter, entryId, openEntry, openCode } = useMemoryRoute();
  const [creating, setCreating] = useState(false);
  const projects = useQuery(projectsQuery());
  // the proposals of the area the tabs list
  const proposed = useQuery(proposedInQuery(filter.project, filter.board));
  const waiting = proposed.data ?? 0;
  const project = projects.data?.find((candidate) => sameKey(candidate.key, filter.project));
  const projectId = project?.id;
  const list = useRef<HTMLElement>(null);
  // where the focus goes once the open entry is gone: the row of that entry, or the list
  const leaving = useRef<{ id: string | null } | null>(null);

  // an address with the key in another case is rewritten to the key of the project
  useEffect(() => {
    if (project !== undefined && project.key !== filter.project) {
      setFilter({ ...filter, project: project.key });
    }
  }, [project, filter, setFilter]);

  useEffect(() => {
    if (entryId !== null || leaving.current === null) return;
    const { id } = leaving.current;
    leaving.current = null;
    const rows = Array.from(list.current?.querySelectorAll<HTMLElement>('[data-memory-id]') ?? []);
    (rows.find((row) => row.dataset['memoryId'] === id) ?? list.current)?.focus();
  }, [entryId]);

  // Up and Down move over the rows in the order they show, and stop at the first and the last.
  function onListKeyDown(event: KeyboardEvent<HTMLElement>) {
    const step = ARROW_STEPS[event.key];
    const from =
      event.target instanceof HTMLElement ? event.target.closest('[data-memory-id]') : null;
    if (step === undefined || from === null || event.altKey || event.ctrlKey || event.metaKey)
      return;
    const rows = Array.from(list.current?.querySelectorAll<HTMLElement>('[data-memory-id]') ?? []);
    const next =
      rows[Math.min(rows.length - 1, Math.max(0, rows.indexOf(from as HTMLElement) + step))];
    event.preventDefault();
    next?.focus();
  }

  // the focus goes back to the row of the entry once it is closed
  function closeEntry(id: string) {
    leaving.current = { id };
    openEntry(null);
  }

  // Down in the search box goes to the first row
  function enterList(): boolean {
    const first = list.current?.querySelector<HTMLElement>('[data-memory-id]');
    first?.focus();
    return first !== null && first !== undefined;
  }

  // Escape closes the open entry from anywhere; text fields, the edit form, dialogs keep it
  const closeOnEscape = useEffectEvent((event: globalThis.KeyboardEvent) => {
    if (event.key !== 'Escape' || entryId === null || event.defaultPrevented) return;
    if (isTextEntry(event.target)) return;
    closeEntry(entryId);
  });
  const entryOpen = entryId !== null;
  useEffect(() => {
    if (!entryOpen) return undefined;
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      closeOnEscape(event);
    };
    document.addEventListener('keydown', onKeyDown);
    return () => {
      document.removeEventListener('keydown', onKeyDown);
    };
  }, [entryOpen]);

  // a new entry starts in the scope of the area the person is in
  const initial: Partial<MemoryDraft> =
    filter.project === '' || projectId === undefined
      ? { scope: 'global' }
      : filter.board === ''
        ? { scope: 'project', projectId }
        : { scope: 'board', projectId, boardId: filter.board };
  const canCreate = filter.project === '' || projectId !== undefined;
  // these views belong to no area: they take the whole width
  const wide = view === 'gaps' || view === 'duplicates' || view === 'upkeep';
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
  function chooseArea(key: string) {
    // an area is a place of its own: choosing one leaves the search over every area
    const next: MemoryFilter = { ...filter, project: key, board: '', all: false };
    openEntry(null, next);
  }
  return (
    <div className="page mem-page">
      <div className="mem-head">
        <h1 className="page-title">Memory</h1>
        <Segmented
          label="Memory view"
          value={view}
          options={project === undefined ? VIEWS_OF_GENERAL : VIEWS_OF_PROJECT}
          onChange={setView}
        />
        <IconButton
          icon="add"
          label="New entry"
          type="button"
          variant="primary"
          disabled={!canCreate || wide || ['code', 'journal', 'context'].includes(view)}
          onClick={() => {
            setCreating(true);
          }}
        />
      </div>
      <div className={wide ? 'mem-body is-gaps' : 'mem-body'}>
        {!wide && (
          <MemoryAreas
            // the graph has no search over every area
            project={view !== 'graph' && searchesAllAreas(filter) ? null : filter.project}
            state={filter.state}
            onChoose={chooseArea}
          />
        )}
        <div className="mem-main">
          {view === 'gaps' ? (
            <GapsPanel project={project} />
          ) : view === 'duplicates' ? (
            <DuplicatesPanel />
          ) : view === 'upkeep' ? (
            <UpkeepPanel
              onDuplicates={() => {
                setView('duplicates');
              }}
            />
          ) : view === 'code' && project !== undefined ? (
            <CodePanel key={project.id} project={project} />
          ) : view === 'context' && project !== undefined ? (
            <ContextPanel key={project.id} project={project} />
          ) : (
            <>
              {view !== 'journal' && (
                <MemoryFilters
                  filter={filter}
                  onChange={setFilter}
                  onEnterList={enterList}
                  searchable={view !== 'graph'}
                />
              )}
              <div
                className={[
                  'mem-layout',
                  view === 'graph' ? 'is-graph' : '',
                  entryId === null ? '' : 'has-detail',
                ]
                  .filter(Boolean)
                  .join(' ')}
              >
                <section
                  ref={list}
                  tabIndex={-1}
                  className="mem-list"
                  aria-label={view === 'graph' ? 'Memory entries' : 'Memory list'}
                  onKeyDown={onListKeyDown}
                >
                  {view === 'journal' ? (
                    <MemoryJournal
                      project={filter.project}
                      selectedId={entryId}
                      onOpen={(id) => {
                        openEntry(id);
                      }}
                    />
                  ) : (
                    <Tabs
                      label="State"
                      tabs={tabs}
                      value={filter.state}
                      onChange={(state) => {
                        setFilter({ ...filter, state });
                      }}
                      panelClassName="mem-list-panel"
                    >
                      {view === 'graph' ? (
                        <MemoryGraph
                          filter={filter}
                          selectedId={entryId}
                          onOpen={openEntry}
                          onOpenCode={openCode}
                        />
                      ) : (
                        <MemoryList filter={filter} selectedId={entryId} onOpen={openEntry} />
                      )}
                    </Tabs>
                  )}
                </section>
                {entryId !== null && (
                  <MemoryDetail
                    key={entryId}
                    id={entryId}
                    onClose={() => {
                      closeEntry(entryId);
                    }}
                    onDeleted={() => {
                      leaving.current = { id: null };
                      openEntry(null);
                    }}
                  />
                )}
              </div>
            </>
          )}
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
