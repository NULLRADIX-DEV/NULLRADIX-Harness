import { useQuery } from '@tanstack/react-query';
import { useEffect, useEffectEvent, useId, useMemo, useRef, useState } from 'react';
import { useLocation, useSearchParams } from 'react-router';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FieldError } from '../../shared/ui/FormError';
import { isModalOpen } from '../../shared/ui/Dialog';
import { inPopover } from '../../shared/ui/popover';
import { ResizeHandle } from '../../shared/ui/ResizeHandle';
import { Segmented } from '../../shared/ui/Segmented';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { BoardManagerDialog } from '../board/BoardManagerDialog';
import { BoardPicker } from '../board/BoardPicker';
import { chooseBoardId } from '../board/useBoardChoice';
import type { Board } from '../boards/queries';
import { TicketDraftDialog } from '../ticketDrafts/TicketDraftDialog';
import { storedRun, type DraftDocument } from '../ticketDrafts/draftStore';
import { CommentPanel } from './comments/CommentPanel';
import { useCommentDraft } from './comments/draft';
import { docCommentsQuery } from './comments/queries';
import { DocContents } from './DocContents';
import { DRAFTS_PARAM, useDocDraft } from './docDrafts';
import {
  DocSearchResults,
  SEARCH_MAX_CHARS,
  searchFieldMessage,
  searchTerm,
  useDocSearch,
} from './DocSearch';
import { DocTools } from './DocTools';
import { DocTree } from './DocTree';
import { DocViewer } from './DocViewer';
import type { Editing } from './editTarget';
import {
  GROUPS,
  GROUP_LABELS,
  NO_FILTER,
  countLabel,
  filterDocs,
  groupsOf,
  type DocFilter,
} from './docTreeModel';
import { TOOLS_MAX, TOOLS_MIN, TREE_MAX, TREE_MIN, docsWidthsSetting } from './docsStorage';
import { useVisitSeen } from './docsSeen';
import { DocTicketsPanel } from './progress/DocTicketsPanel';
import { bySpec } from './progress/progress';
import { docTicketsQuery, specProgressQuery, type DocTicket } from './progress/queries';
import { DOCS_WATCH, docFileQuery, docsQuery, type DocSource } from './queries';
import { QuestionDraftDialog } from './questions/QuestionDraftDialog';
import { useKeptQuestions } from './questions/queries';
import { storedQuestionRun } from './questions/questionStore';
import { ReviseDialog, type ReviseOpening } from './revise/ReviseDialog';
import { storedRevision, useStoredRevision } from './revise/reviseStore';
import { SectionEditor } from './SectionEditor';

type Panel = 'none' | 'files' | 'tools';

const NO_TICKETS: readonly DocTicket[] = [];

// The field above the tree filters the names, or searches the text of every document.
type FindMode = 'names' | 'text';

const FIND_MODES: readonly { value: FindMode; label: string }[] = [
  { value: 'names', label: 'Names' },
  { value: 'text', label: 'Search text' },
];

const NO_DOCUMENTS =
  'Specs and plans go to docs/superpowers, maps to docs/clarification, ADRs to docs/adr, terms to GLOSSARY.md.';

function sourceTitle(source: DocSource): string {
  switch (source.state) {
    case 'no-repository':
      return 'This board has no repository.';
    case 'no-checkout':
      return 'The repository of this board has no checkout on this machine.';
    case 'checkout-gone':
      return source.root
        ? `The checkout folder of this board is missing: ${source.root}.`
        : 'The checkout folder of this board is missing.';
    case 'ready':
      return 'No documents yet.';
  }
}

// Tree, document and tools of one board; narrow windows show the tree and the tools as drawers.
export function DocsBench({
  board,
  boards,
  shellRefused,
  onShellRefused,
}: {
  board: Board;
  boards: readonly Board[];
  // the desktop shell turned a call to open a document down; the menu stays away for the visit
  shellRefused: boolean;
  onShellRefused: () => void;
}) {
  const [params, setParams] = useSearchParams();
  const path = params.get('path');
  const location = useLocation();
  const list = useQuery({ ...docsQuery(board.projectId, board.id), ...DOCS_WATCH });
  const items = useMemo(() => list.data?.items ?? [], [list.data]);
  const ready = list.data?.source.state === 'ready';
  // no list counts while one is read again or has no checkout: it may be older or empty
  const since = useVisitSeen(board.id, ready && !list.isFetching ? list.data?.items : undefined);
  const item = items.find((candidate) => candidate.path === path);
  const file = useQuery({
    ...docFileQuery(board.projectId, board.id, path ?? '', item?.modifiedAt ?? 0),
    enabled: ready && path !== null && item?.tooLarge !== true,
  });
  const [draft, setDraft] = useCommentDraft(board.id, path);
  const comments = useQuery({
    ...docCommentsQuery(board.projectId, board.id, path ?? ''),
    enabled: ready && path !== null && item?.tooLarge !== true,
  });
  const openComments = useMemo(
    () => (comments.data?.items ?? []).filter((comment) => comment.status === 'open'),
    [comments.data],
  );
  // the pies are a hint: a progress that cannot be read leaves the icons as they are
  const specs = useQuery({ ...specProgressQuery(board.projectId), enabled: ready });
  const progress = useMemo(() => bySpec(specs.data?.items ?? []), [specs.data]);
  // only a document the list names has tickets to ask for
  const tickets = useQuery({
    ...docTicketsQuery(board.projectId, board.id, path ?? ''),
    enabled: ready && path !== null && item !== undefined,
  });
  // a list that is cut off cannot say a document is gone
  const listedPaths = useMemo(
    () =>
      ready && list.data?.truncated !== true ? new Set(items.map((entry) => entry.path)) : null,
    [ready, list.data, items],
  );
  const ticketDraft = useDocDraft(board.id, listedPaths);
  // the dialog of the drafts: a new run for a document, or the one this browser kept
  const [drafting, setDrafting] = useState<{ document: DraftDocument; resume: boolean } | null>(
    null,
  );
  const keptQuestions = useKeptQuestions(board.id);
  // a search this browser kept resumes its dialog on the first visit of the board, as a revision
  const [searching, setSearching] = useState<{ document: DraftDocument; resume: boolean } | null>(
    () => {
      const kept = storedQuestionRun(board.id);
      return kept === null
        ? null
        : { document: { path: kept.path, title: kept.title }, resume: true };
    },
  );
  const [draftsOnly, setDraftsOnly] = useState(false);
  const onlyDrafts = draftsOnly && ticketDraft !== null;
  const [filter, setFilter] = useState<DocFilter>(NO_FILTER);
  // a term in the address came from a search, so the page opens in that mode
  const [mode, setMode] = useState<FindMode>(() => (params.get('q') === null ? 'names' : 'text'));
  const [searchText, setSearchText] = useState(() => params.get('q') ?? '');
  const search = useDocSearch(board.projectId, board.id, searchText, ready && mode === 'text');
  const searchProblem = searchFieldMessage(search.query.error);
  const searchProblemId = useId();
  const marked = searchTerm(params.get('q') ?? '');
  const [panel, setPanel] = useState<Panel>('none');
  const [managing, setManaging] = useState(false);
  // kept here, not in the viewer, so the typed text outlives a view that goes away
  const [editing, setEditing] = useState<(Editing & { projectId: string; boardId: string }) | null>(
    null,
  );
  // a revision this browser kept resumes its dialog on the first visit of the board
  const [revising, setRevising] = useState<ReviseOpening | null>(() => {
    const kept = storedRevision(board.id);
    return kept === null ? null : { kind: 'resume', revision: kept };
  });
  const keptRevision = useStoredRevision(board.id);
  const widths = docsWidthsSetting.use();
  const bench = useRef<HTMLDivElement>(null);
  const files = useRef<HTMLElement>(null);
  const tools = useRef<HTMLElement>(null);
  const article = useRef<HTMLElement>(null);
  const listed = useMemo(
    () => (onlyDrafts ? items.filter((candidate) => candidate.path === ticketDraft.path) : items),
    [items, onlyDrafts, ticketDraft],
  );
  const groups = groupsOf(items);
  const shown = mode === 'names' ? filterDocs(listed, filter).length : items.length;
  const hasDocuments = ready && items.length > 0;
  const names = mode === 'names';

  // a link asks for the drafts of the board once, also on a page already shown
  const [linked, setLinked] = useState<string | null>(null);
  if (params.get(DRAFTS_PARAM) === '1' && linked !== location.key) {
    setLinked(location.key);
    const kept = storedRun(board.id)?.document ?? null;
    if (kept !== null) setDrafting({ document: kept, resume: true });
  }
  const linkedDrafts = params.has(DRAFTS_PARAM);
  useEffect(() => {
    if (!linkedDrafts) return;
    setParams(
      (previous) => {
        const next = new URLSearchParams(previous);
        next.delete(DRAFTS_PARAM);
        return next;
      },
      { replace: true },
    );
  }, [linkedDrafts, setParams]);

  // a document chosen by name drops the term of an earlier search
  function href(docPath: string, term: string | null = null): string {
    const next = new URLSearchParams(params);
    next.set('path', docPath);
    if (term === null) next.delete('q');
    else next.set('q', term);
    return `?${next.toString()}`;
  }

  // another board has other documents, so what was open here ends
  function pick(boardId: string) {
    chooseBoardId(boardId);
    setParams((previous) => {
      const next = new URLSearchParams(previous);
      for (const name of ['board', 'path', 'q']) next.delete(name);
      return next;
    });
  }

  const closeFor = useEffectEvent((event: Event) => {
    if (event instanceof KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented) return;
      const bar = document.querySelector<HTMLElement>(`[data-panel-button="${panel}"]`);
      setPanel('none');
      bar?.focus();
      return;
    }
    const inside = event.target instanceof Element && event.target.closest('.docs-drawer-scope');
    if (inside || inPopover(event) || isModalOpen()) return;
    setPanel('none');
  });
  useEffect(() => {
    if (panel === 'none') return undefined;
    const listener = (event: Event) => {
      closeFor(event);
    };
    document.addEventListener('keydown', listener);
    document.addEventListener('pointerdown', listener);
    return () => {
      document.removeEventListener('keydown', listener);
      document.removeEventListener('pointerdown', listener);
    };
  }, [panel]);

  // the document takes the focus back from the box that went away
  function closeDraft() {
    setDraft(null);
    article.current?.focus();
  }

  function togglePanel(which: 'files' | 'tools') {
    setPanel(panel === which ? 'none' : which);
  }

  function setWidth(name: 'tree' | 'tools', px: number | null) {
    docsWidthsSetting.set({ ...widths, [name]: px });
  }

  function live(name: '--docs-tree-w' | '--docs-tools-w', px: number | null) {
    if (px === null) bench.current?.style.removeProperty(name);
    else bench.current?.style.setProperty(name, `${String(px)}px`);
  }

  const style: Record<string, string> = {};
  if (widths.tree !== null) style['--docs-tree-w'] = `${String(widths.tree)}px`;
  if (widths.tools !== null) style['--docs-tools-w'] = `${String(widths.tools)}px`;

  function main() {
    if (list.isPending) {
      return (
        <SkeletonGroup label="the documents" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="160px" />
        </SkeletonGroup>
      );
    }
    if (list.isError) {
      return (
        <Alert
          tone="danger"
          title="Could not load the documents."
          onRetry={() => {
            void list.refetch();
          }}
        />
      );
    }
    const { source } = list.data;
    if (source.state === 'no-repository') {
      return (
        <EmptyState
          title={sourceTitle(source)}
          action={
            <Button
              onClick={() => {
                setManaging(true);
              }}
            >
              Manage boards
            </Button>
          }
        />
      );
    }
    if (!ready) return <EmptyState title={sourceTitle(source)} />;
    if (items.length === 0) return <EmptyState title="No documents yet." hint={NO_DOCUMENTS} />;
    if (path === null) return <EmptyState title="Choose a document to read." />;
    return (
      <DocViewer
        key={path}
        path={path}
        item={item}
        file={file}
        articleRef={article}
        opener={{
          projectId: board.projectId,
          boardId: board.id,
          available: !shellRefused,
          onUnavailable: () => {
            // the menu holding the focus goes away; the document takes it, not the page
            article.current?.focus();
            onShellRefused();
          },
        }}
        term={marked}
        jump={location.key}
        onEdit={(next) => {
          setEditing({ ...next, projectId: board.projectId, boardId: board.id });
        }}
        onRevise={(next) => {
          setRevising({ kind: 'new', path: next.path, start: next.start });
        }}
        comments={openComments}
        tickets={tickets.data?.items ?? NO_TICKETS}
        onComment={(target) => {
          setDraft({ ...target, boardId: board.id, path });
          // the box is in the tools, which narrow windows keep in a drawer
          setPanel('tools');
        }}
      />
    );
  }

  return (
    <>
      <div className="docs-head">
        <h1 className="page-title">Docs</h1>
        {hasDocuments && (
          <span className="docs-count muted">{countLabel(items.length, shown)}</span>
        )}
        <div className="docs-bar docs-drawer-scope">
          <Button
            className="small"
            data-panel-button="files"
            aria-pressed={panel === 'files'}
            onClick={() => {
              togglePanel('files');
            }}
          >
            Files
          </Button>
          {keptRevision !== null && revising === null && (
            <Button
              className="small"
              onClick={() => {
                setRevising({ kind: 'resume', revision: keptRevision });
              }}
            >
              Open revision
            </Button>
          )}
          {hasDocuments && (
            <Button
              className="small"
              data-panel-button="tools"
              aria-pressed={panel === 'tools'}
              onClick={() => {
                togglePanel('tools');
              }}
            >
              Tools
            </Button>
          )}
        </div>
      </div>
      <div
        ref={bench}
        className={hasDocuments ? 'docs-bench' : 'docs-bench is-bare'}
        data-panel={panel}
        style={style}
      >
        <aside ref={files} className="docs-files docs-drawer-scope" aria-label="Files">
          <div className="docs-files-head">
            <BoardPicker boards={boards} value={board.id} onChange={pick} />
            {hasDocuments && (
              <>
                <Segmented label="Find by" value={mode} options={FIND_MODES} onChange={setMode} />
                <input
                  type="search"
                  className="docs-filter"
                  aria-label={names ? 'Filter documents' : 'Search document text'}
                  placeholder={
                    names ? 'Filter by name or title' : 'Search the text of all documents'
                  }
                  maxLength={names ? undefined : SEARCH_MAX_CHARS}
                  aria-invalid={!names && searchProblem !== undefined ? true : undefined}
                  aria-describedby={
                    !names && searchProblem !== undefined ? searchProblemId : undefined
                  }
                  value={names ? filter.text : searchText}
                  onChange={(event) => {
                    if (names) setFilter({ ...filter, text: event.target.value });
                    else setSearchText(event.target.value);
                  }}
                />
                {!names && <FieldError id={searchProblemId} message={searchProblem} />}
                {names && (groups.length > 1 || ticketDraft !== null) && (
                  <div role="group" aria-label="Kind" className="docs-chips">
                    <GroupChip
                      label="All"
                      on={filter.group === null && !onlyDrafts}
                      onClick={() => {
                        setDraftsOnly(false);
                        setFilter({ ...filter, group: null });
                      }}
                    />
                    {ticketDraft !== null && (
                      <GroupChip
                        label="Drafts"
                        on={onlyDrafts}
                        onClick={() => {
                          setDraftsOnly(true);
                          setFilter({ ...filter, group: null });
                        }}
                      />
                    )}
                    {GROUPS.filter((group) => groups.includes(group)).map((group) => (
                      <GroupChip
                        key={group}
                        label={GROUP_LABELS[group]}
                        on={filter.group === group && !onlyDrafts}
                        onClick={() => {
                          setDraftsOnly(false);
                          setFilter({ ...filter, group });
                        }}
                      />
                    ))}
                  </div>
                )}
              </>
            )}
          </div>
          {hasDocuments && (
            <div className="docs-files-tree">
              {names ? (
                <>
                  <DocTree
                    boardId={board.id}
                    docs={listed}
                    filter={filter}
                    currentPath={path}
                    since={since}
                    progress={progress}
                    writing={ticketDraft?.state === 'running' ? ticketDraft.path : null}
                    href={href}
                    onNavigate={() => {
                      setPanel('none');
                    }}
                  />
                  {list.data?.truncated === true && (
                    <p className="muted docs-note">Only the first 500 documents are shown.</p>
                  )}
                </>
              ) : (
                <DocSearchResults
                  run={search}
                  href={href}
                  open={{ path, term: marked }}
                  onNavigate={() => {
                    setPanel('none');
                  }}
                />
              )}
            </div>
          )}
        </aside>
        {hasDocuments && (
          <ResizeHandle
            className="docs-resize docs-resize-tree"
            label="Resize the file tree"
            grow={1}
            value={widths.tree}
            bounds={() => ({ min: TREE_MIN, max: TREE_MAX })}
            measure={() => files.current?.getBoundingClientRect().width ?? TREE_MIN}
            onLive={(px) => {
              live('--docs-tree-w', px);
            }}
            onCommit={(px) => {
              setWidth('tree', px);
            }}
          />
        )}
        <section className="docs-main" aria-label="Document">
          {main()}
        </section>
        {hasDocuments && (
          <>
            <ResizeHandle
              className="docs-resize docs-resize-tools"
              label="Resize the tools"
              grow={-1}
              value={widths.tools}
              bounds={() => ({ min: TOOLS_MIN, max: TOOLS_MAX })}
              measure={() => tools.current?.getBoundingClientRect().width ?? TOOLS_MIN}
              onLive={(px) => {
                live('--docs-tools-w', px);
              }}
              onCommit={(px) => {
                setWidth('tools', px);
              }}
            />
            <aside ref={tools} className="docs-tools docs-drawer-scope" aria-label="Tools">
              {item !== undefined && (
                <DocTools
                  key={`tools:${item.path}`}
                  boardId={board.id}
                  ticketTotal={
                    tickets.isPending
                      ? undefined
                      : tickets.isError
                        ? null
                        : tickets.data.items.length
                  }
                  tooLarge={item.tooLarge}
                  draft={ticketDraft?.path === item.path ? ticketDraft : null}
                  waiting={ticketDraft?.state === 'ready' ? ticketDraft : null}
                  onCreate={() => {
                    setDrafting({
                      document: { path: item.path, title: item.title },
                      resume: false,
                    });
                  }}
                  onOpen={(kept) => {
                    setDrafting({ document: { path: kept.path, title: kept.title }, resume: true });
                  }}
                  found={keptQuestions}
                  onFind={() => {
                    setSearching({
                      document: { path: item.path, title: item.title },
                      resume: false,
                    });
                  }}
                  onOpenFound={(kept) => {
                    setSearching({
                      document: { path: kept.path, title: kept.title },
                      resume: true,
                    });
                  }}
                />
              )}
              {file.data === undefined ? (
                <>
                  <h2 className="docs-tools-title">Contents</h2>
                  {path === null && (
                    <p className="muted docs-tools-note">Open a document to see its contents.</p>
                  )}
                </>
              ) : (
                <DocContents
                  sections={file.data.sections}
                  articleRef={article}
                  onJump={() => {
                    setPanel('none');
                  }}
                />
              )}
              {item !== undefined && (
                <DocTicketsPanel
                  key={`tickets:${item.path}`}
                  query={tickets}
                  sections={file.data?.sections ?? null}
                  articleRef={article}
                  onJump={() => {
                    setPanel('none');
                  }}
                />
              )}
              {file.data !== undefined && path !== null && (
                <CommentPanel
                  key={path}
                  projectId={board.projectId}
                  boardId={board.id}
                  path={path}
                  query={comments}
                  draft={draft}
                  articleRef={article}
                  onDraftClose={closeDraft}
                  onDraftSent={closeDraft}
                  onJump={() => {
                    setPanel('none');
                  }}
                />
              )}
            </aside>
          </>
        )}
      </div>
      {editing !== null && (
        <SectionEditor
          projectId={editing.projectId}
          boardId={editing.boardId}
          path={editing.path}
          start={editing.start}
          target={editing.target}
          onClose={() => {
            setEditing(null);
          }}
        />
      )}
      {revising !== null && (
        <ReviseDialog
          projectId={board.projectId}
          boardId={board.id}
          opening={revising}
          onApplied={(applied) => {
            if (applied !== path) setParams({ ...Object.fromEntries(params), path: applied });
          }}
          onClose={() => {
            setRevising(null);
            // the dialog returns the focus to its opener; one that went away leaves it on the page
            setTimeout(() => {
              if (document.activeElement === document.body) article.current?.focus();
            });
          }}
        />
      )}
      {drafting !== null && (
        <TicketDraftDialog
          key={`${drafting.document.path}:${String(drafting.resume)}`}
          board={board}
          document={drafting.document}
          resume={drafting.resume}
          onClose={() => {
            setDrafting(null);
          }}
        />
      )}
      {searching !== null && (
        <QuestionDraftDialog
          key={`${searching.document.path}:${String(searching.resume)}`}
          board={board}
          document={searching.document}
          resume={searching.resume}
          onClose={() => {
            setSearching(null);
          }}
        />
      )}
      {managing && (
        <BoardManagerDialog
          onClose={() => {
            setManaging(false);
          }}
        />
      )}
    </>
  );
}

function GroupChip({ label, on, onClick }: { label: string; on: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      className={on ? 'docs-chip on' : 'docs-chip'}
      aria-pressed={on}
      onClick={onClick}
    >
      {label}
    </button>
  );
}
