import { useQuery } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { useId, useState } from 'react';
import { useSearchParams } from 'react-router';
import { Button } from '../../shared/ui/Button';
import { Select } from '../../shared/ui/Select';
import { IconButton } from '../../shared/ui/IconButton';
import { projectsQuery } from '../projects/queries';
import { boardsQuery } from '../boards/queries';
import { pickBoard } from '../board/boardChoice';
import { useBoardChoice } from '../board/useBoardChoice';
import '../board/board.css';
import { AskQuestionDialog } from './AskQuestionDialog';
import { NO_FILTER, filterQuestions, isFiltering, type QuestionFilter } from './filter';
import { QuestionDetail, STATE_LABELS } from './QuestionDetail';
import { QuestionFilters } from './QuestionFilters';
import { questionsQuery, type Question, type QuestionCounts, type StateFilter } from './queries';
import { QUESTION_PARAM, QUESTION_TICKET_PARAM } from './params';
import { useStoredOpen } from './useStoredOpen';
import './questions.css';

export { QUESTION_PARAM } from './params';
const LIST_KEY = 'nullradix-questions-list';
const RAIL_KEY = 'nullradix-questions-rail';

const FILTERS: readonly StateFilter[] = ['open', 'answered', 'discarded', 'all'];

function count(counts: QuestionCounts | undefined, filter: StateFilter): number | null {
  if (!counts) return null;
  return filter === 'all' ? counts.open + counts.answered + counts.discarded : counts[filter];
}

function QuestionRow({
  question,
  selected,
  onOpen,
}: {
  question: Question;
  selected: boolean;
  onOpen: (key: string) => void;
}) {
  return (
    <li>
      <button
        type="button"
        className={selected ? 'qx-row on' : 'qx-row'}
        aria-current={selected ? 'true' : undefined}
        onClick={() => {
          onOpen(question.key);
        }}
      >
        <span className="card-id">{question.key}</span>
        <span className="qx-row-title">{question.title}</span>
        <span className="chips">
          {question.state !== 'open' && (
            <span className={`badge qx-state-${question.state}`}>
              {STATE_LABELS[question.state]}
            </span>
          )}
          {question.ready && <span className="badge waiting">Ready</span>}
          {question.waitingOn.length > 0 && (
            <span className="badge">
              waits on {question.waitingOn.map((w) => w.key).join(', ')}
            </span>
          )}
          {question.researched && (
            <span className="badge">
              {question.optionCount === 1 ? '1 option' : `${String(question.optionCount)} options`}
            </span>
          )}
          {question.tickets.map((ticket) => (
            <span key={ticket.key} className="tag">
              {ticket.key}
            </span>
          ))}
        </span>
      </button>
    </li>
  );
}

// Questions of one project: states with counts, search and filters, the list beside the question.
export function QuestionsPage() {
  const projects = useQuery(projectsQuery());
  const boards = useQuery(boardsQuery());
  const boardChoice = useBoardChoice();
  const [chosen, setChosen] = useState<string | null>(null);
  const [filter, setFilter] = useState<StateFilter>('open');
  const [searchParams, setSearchParams] = useSearchParams();
  const [criteria, setCriteria] = useState<QuestionFilter>(() => ({
    ...NO_FILTER,
    link: searchParams.get(QUESTION_TICKET_PARAM) ?? '',
  }));
  const [filtersOpen, setFiltersOpen] = useState(() => criteria.link !== '');
  const [asking, setAsking] = useState(false);
  const [listOpen, toggleList] = useStoredOpen(LIST_KEY);
  const [railOpen, toggleRail] = useStoredOpen(RAIL_KEY);
  const filterId = useId();
  const fallback = boards.data ? pickBoard(boards.data, boardChoice)?.projectId : undefined;
  const projectId = chosen ?? fallback ?? projects.data?.[0]?.id;
  const project = projects.data?.find((entry) => entry.id === projectId);
  const list = useQuery({
    ...questionsQuery(projectId ?? '', filter),
    enabled: projectId !== undefined,
  });
  const openKey = searchParams.get(QUESTION_PARAM);
  const items = list.data?.items ?? [];
  const shown = filterQuestions(items, criteria);
  const filtering = isFiltering(criteria);

  function open(key: string) {
    setSearchParams({ [QUESTION_PARAM]: key });
  }

  return (
    <div className="page qx-page">
      <div className="db-board-head">
        <h1 className="page-title">Questions</h1>
        <div className="qx-tools">
          <label className="field qx-search">
            <span className="visually-hidden">Search questions</span>
            <input
              type="search"
              placeholder="Search questions"
              value={criteria.text}
              onChange={(event) => {
                setCriteria({ ...criteria, text: event.target.value });
              }}
            />
          </label>
          <Button
            type="button"
            className={filtersOpen ? 'small on' : 'small'}
            aria-expanded={filtersOpen}
            aria-controls={filterId}
            onClick={() => {
              setFiltersOpen(!filtersOpen);
            }}
          >
            {isFiltering(criteria, false) ? 'Filters (on)' : 'Filters'}
          </Button>
          <IconButton
            icon="add"
            label="New question"
            type="button"
            variant="primary"
            disabled={project === undefined}
            onClick={() => {
              setAsking(true);
            }}
          />
        </div>
        {projects.data && projectId !== undefined && (
          <label className="field db-board-picker">
            <span className="visually-hidden">Project</span>
            <Select
              value={projectId}
              options={projects.data.map((project) => ({
                value: project.id,
                label: `${project.key} ${project.name}`,
              }))}
              onChange={(project) => {
                setChosen(project);
                setSearchParams({});
              }}
            />
          </label>
        )}
      </div>
      {projects.data?.length === 0 && (
        <div className="state empty">
          <h2>No project yet</h2>
          <p>Create a project under Settings first.</p>
        </div>
      )}
      {filtersOpen && (
        <div id={filterId} className="qx-filter-row">
          <QuestionFilters questions={items} value={criteria} onChange={setCriteria} />
          {filtering && (
            <Button
              type="button"
              className="small"
              onClick={() => {
                setCriteria(NO_FILTER);
              }}
            >
              Reset filters
            </Button>
          )}
        </div>
      )}
      {projectId !== undefined && (
        <div className={listOpen ? 'qx-layout' : 'qx-layout list-closed'}>
          {!listOpen && (
            <button
              type="button"
              className="qx-list-toggle closed"
              aria-expanded="false"
              aria-label={`Show the question list, ${shown.length === 1 ? '1 question' : `${String(shown.length)} questions`}`}
              title="Show the question list"
              onClick={toggleList}
            >
              <span aria-hidden="true">&rsaquo;</span>
              <span className="qx-vertical">Questions</span>
              <span className="badge">{shown.length}</span>
            </button>
          )}
          <section className="qx-list" aria-label="Question list" hidden={!listOpen}>
            <button
              type="button"
              className="qx-list-toggle"
              aria-expanded="true"
              onClick={toggleList}
            >
              <span aria-hidden="true">&lsaquo;</span> Hide the list
            </button>
            <div role="tablist" aria-label="State" className="qx-filters">
              {FILTERS.map((state) => {
                const number = count(list.data?.counts, state);
                const label = state === 'all' ? 'All' : STATE_LABELS[state];
                return (
                  <button
                    key={state}
                    type="button"
                    role="tab"
                    aria-selected={filter === state}
                    className={filter === state ? 'qx-filter on' : 'qx-filter'}
                    onClick={() => {
                      setFilter(state);
                    }}
                  >
                    {number === null ? label : `${label} (${String(number)})`}
                  </button>
                );
              })}
            </div>
            {list.status === 'pending' && (
              <SkeletonGroup label="questions" className="skeleton-stack">
                <Skeleton variant="block" height="56px" />
                <Skeleton variant="block" height="56px" />
                <Skeleton variant="block" height="56px" />
              </SkeletonGroup>
            )}
            {list.status === 'error' && (
              <Alert
                tone="danger"
                title="Could not load the questions."
                onRetry={() => {
                  void list.refetch();
                }}
              />
            )}
            {list.data && shown.length === 0 && (
              <EmptyState
                title={filtering ? 'No questions match these filters.' : 'No questions here.'}
                hint={
                  filtering
                    ? 'Clear a filter to see more.'
                    : 'Open questions of the dispatcher show up here.'
                }
              />
            )}
            {shown.length > 0 && (
              <ul className="qx-rows">
                {shown.map((question) => (
                  <QuestionRow
                    key={question.key}
                    question={question}
                    selected={question.key === openKey}
                    onOpen={open}
                  />
                ))}
              </ul>
            )}
          </section>
          {openKey !== null && (
            <QuestionDetail
              key={openKey}
              questionKey={openKey}
              railOpen={railOpen}
              onToggleRail={toggleRail}
            />
          )}
        </div>
      )}
      {asking && project !== undefined && (
        <AskQuestionDialog
          projectId={project.id}
          projectKey={project.key}
          onClose={() => {
            setAsking(false);
          }}
          onCreated={(detail) => {
            setAsking(false);
            open(detail.question.key);
          }}
        />
      )}
    </div>
  );
}
