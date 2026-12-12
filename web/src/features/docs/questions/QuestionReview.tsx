import { useEffect, useId, useRef, useState, type KeyboardEvent, type Ref } from 'react';
import { Link } from 'react-router';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { DiscardPrompt } from '../../../shared/ui/DiscardPrompt';
import { EmptyState } from '../../../shared/ui/EmptyState';
import { FieldError, FormError } from '../../../shared/ui/FormError';
import { IconButton } from '../../../shared/ui/IconButton';
import { Input } from '../../../shared/ui/Input';
import { QUESTION_PARAM } from '../../questions/params';
import { LeftOut } from '../../ticketDrafts/DraftReview';
import { StepHeading } from '../../ticketDrafts/DraftSteps';
import { linesText } from '../../ticketDrafts/draftModel';
import {
  TITLE_MAX,
  canCreate,
  cutText,
  descriptionRoom,
  hasAnswer,
  hasTitle,
  type QuestionRow,
} from './create';
import { TITLE_MISSING, questionCount, type RowProblem } from './messages';
import type { DroppedQuestion } from './queries';
import './questionDrafts.css';

// A question that was made, with what became of its answer.
export interface MadeQuestion {
  key: string;
  title: string;
  answered: boolean;
  // why the answer was refused; the question is open
  answerProblem: string | null;
}

const NO_PROBLEM: RowProblem = { fields: new Map(), message: null };

function tileProblem(problem: RowProblem | undefined): string | null {
  if (problem === undefined) return null;
  return problem.message ?? [...problem.fields.values()][0] ?? null;
}

// "5 created, 1 answer not saved"; nothing to say while every answer went through.
export function madeSummary(made: readonly MadeQuestion[]): string | null {
  const lost = made.filter((one) => one.answerProblem !== null).length;
  if (lost === 0) return null;
  return `${String(made.length)} created, ${String(lost)} ${lost === 1 ? 'answer' : 'answers'} not saved`;
}

function Made({ made, ref }: { made: readonly MadeQuestion[]; ref: Ref<HTMLElement> }) {
  if (made.length === 0) return null;
  return (
    <section ref={ref} tabIndex={-1} className="qdraft-made" aria-label="Created questions">
      <p className="muted draft-hint">Created so far</p>
      <ul>
        {made.map((one) => (
          <li key={one.key}>
            <Link className="mono" to={`/questions?${QUESTION_PARAM}=${one.key}`}>
              {one.key}
            </Link>{' '}
            <span>{one.title}</span>{' '}
            <Badge size="sm" tone={one.answered ? 'ok' : 'neutral'}>
              {one.answered ? 'Answered' : 'Open'}
            </Badge>
            {one.answerProblem !== null && (
              <span className="form-error qdraft-made-problem">
                The answer was not saved and the question is still open: {one.answerProblem}
              </span>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Tile({
  row,
  number,
  selected,
  problem,
  onSelect,
}: {
  row: QuestionRow;
  number: number;
  selected: boolean;
  problem: RowProblem | undefined;
  onSelect: () => void;
}) {
  const titled = hasTitle(row);
  const failed = problem !== undefined;
  const message = tileProblem(problem);
  return (
    <li className="draft-tile" data-selected={selected ? 'true' : undefined}>
      <button
        type="button"
        className="draft-tile-button"
        data-tile=""
        data-invalid={failed || !titled ? 'true' : undefined}
        tabIndex={selected ? 0 : -1}
        aria-current={selected ? 'true' : undefined}
        onClick={onSelect}
      >
        <span className="draft-number">#{number}</span>
        <span className="draft-main">
          {titled ? (
            <strong className="draft-title">{row.title}</strong>
          ) : (
            <strong className="draft-title muted">Untitled</strong>
          )}
          {row.source !== undefined && (
            <span className="muted draft-source">
              <span>{linesText(row.source)}</span>
              {row.source.heading != null && row.source.heading !== '' && (
                <span className="draft-source-heading">{row.source.heading}</span>
              )}
            </span>
          )}
          {hasAnswer(row) && (
            <Badge size="sm" tone="accent">
              Has an answer
            </Badge>
          )}
          {!titled && (
            <Badge tone="danger" size="sm">
              Needs a title
            </Badge>
          )}
          {failed && titled && (
            <Badge tone="danger" size="sm">
              Not created
            </Badge>
          )}
          {message !== null && <span className="form-error qdraft-tile-problem">{message}</span>}
        </span>
      </button>
    </li>
  );
}

// One tile per draft; the arrow keys, Home and End move the selection and the focus.
function Tiles({
  rows,
  selected,
  problems,
  onSelect,
}: {
  rows: readonly QuestionRow[];
  selected: number;
  problems: ReadonlyMap<number, RowProblem>;
  onSelect: (index: number) => void;
}) {
  const list = useRef<HTMLUListElement>(null);

  function onKeyDown(event: KeyboardEvent<HTMLUListElement>) {
    const target = {
      ArrowDown: selected + 1,
      ArrowUp: selected - 1,
      Home: 0,
      End: rows.length - 1,
    }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    const next = Math.min(Math.max(target, 0), rows.length - 1);
    onSelect(next);
    list.current?.querySelectorAll<HTMLElement>('[data-tile]')[next]?.focus();
  }

  return (
    <ul ref={list} className="draft-list" aria-label="Questions" onKeyDown={onKeyDown}>
      {rows.map((row, index) => (
        <Tile
          key={row.id}
          row={row}
          number={index + 1}
          selected={index === selected}
          problem={problems.get(row.id)}
          onSelect={() => {
            onSelect(index);
          }}
        />
      ))}
    </ul>
  );
}

type Field = 'title' | 'description' | 'answer';

function Detail({
  row,
  number,
  path,
  problem,
  pending,
  onChange,
  onRemove,
}: {
  row: QuestionRow;
  number: number;
  path: string;
  problem: RowProblem;
  pending: boolean;
  onChange: (field: Field, value: string) => void;
  onRemove: () => void;
}) {
  const headingId = useId();
  const errorId = useId();
  const titleProblem = problem.fields.get('title') ?? (hasTitle(row) ? undefined : TITLE_MISSING);
  const descriptionProblem = problem.fields.get('description');
  const room = descriptionRoom(row, path);
  const aria = (field: string, message: string | undefined) =>
    message === undefined
      ? {}
      : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-${field}` };
  return (
    <section className="draft-detail" aria-labelledby={headingId}>
      <div className="draft-detail-head">
        <h4 id={headingId} className="draft-detail-title" tabIndex={-1}>
          Question #{number}
        </h4>
        <IconButton
          icon="remove"
          label={`Remove question #${String(number)}`}
          disabled={pending}
          onClick={onRemove}
        />
      </div>
      <fieldset className="draft-fields" disabled={pending}>
        {problem.message !== null && (
          <p className="form-error" role="alert">
            {problem.message}
          </p>
        )}
        <label className="field">
          <span>Title</span>
          <input
            value={row.title}
            maxLength={TITLE_MAX}
            aria-required="true"
            autoComplete="off"
            {...aria('title', titleProblem)}
            onChange={(event) => {
              onChange('title', event.target.value);
            }}
          />
        </label>
        <FieldError id={`${errorId}-title`} message={titleProblem} />
        <label className="field">
          <span>Description</span>
          <Input
            multiline
            rows={6}
            {...aria('description', descriptionProblem)}
            value={row.description}
            onChange={(text) => {
              onChange('description', cutText(text, room));
            }}
          />
        </label>
        <FieldError
          id={`${errorId}-description`}
          message={
            descriptionProblem !== undefined && row.source !== undefined
              ? `${descriptionProblem} The limit includes the source line.`
              : descriptionProblem
          }
        />
        {row.description.length >= room && (
          <p className="muted draft-hint">
            The description is at its limit of {String(room)} characters.
          </p>
        )}
        <label className="field">
          <span>Answer (optional)</span>
          <Input
            multiline
            rows={4}
            placeholder="Do you know the answer? Then the question is created as answered."
            value={row.answer}
            onChange={(text) => {
              onChange('answer', text);
            }}
          />
        </label>
      </fieldset>
    </section>
  );
}

// Tiles on the left, the selected question's fields on the right, stacked on a narrow screen.
export function QuestionReview({
  path,
  rows,
  onRows,
  dropped,
  refusal,
  problems,
  made,
  found,
  problem,
  pending,
  leaving,
  onClose,
  onLeave,
  onKeep,
}: {
  path: string;
  rows: readonly QuestionRow[];
  onRows: (rows: QuestionRow[], changed: { id: number; field: Field } | null) => void;
  dropped: readonly DroppedQuestion[];
  // what the last Create refused: a new value for each refusal, whatever is edited after
  refusal: ReadonlyMap<number, RowProblem>;
  // what is still to say about the drafts, by draft id
  problems: ReadonlyMap<number, RowProblem>;
  made: readonly MadeQuestion[];
  // how many drafts the run gave, the made ones included
  found: number;
  problem: string | null;
  pending: boolean;
  // drafts are about to be thrown away: the person is asked first
  leaving: boolean;
  onClose: () => void;
  onLeave: () => void;
  onKeep: () => void;
}) {
  const hintId = useId();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const side = useRef<HTMLDivElement>(null);
  const detail = useRef<HTMLDivElement>(null);
  const empty = useRef<HTMLDivElement>(null);
  const madeList = useRef<HTMLElement>(null);
  const wasPending = useRef(false);
  const focusTile = useRef(false);
  const asked = useRef(false);
  const [seen, setSeen] = useState(refusal);

  const at = rows.findIndex((row) => row.id === selectedId);
  const selected = at < 0 ? 0 : at;
  const current = rows[selected];
  const summary = madeSummary(made);
  const untitled = rows.filter((row) => !hasTitle(row)).length;

  // the first refused draft shows with its messages
  if (seen !== refusal) {
    setSeen(refusal);
    const [first] = [...refusal.keys()].filter((id) => rows.some((row) => row.id === id));
    if (first !== undefined) setSelectedId(first);
  }

  useEffect(() => {
    if (!focusTile.current) return;
    focusTile.current = false;
    const all = side.current?.querySelectorAll<HTMLElement>('[data-tile]');
    if (all === undefined || all.length === 0) empty.current?.focus();
    else all[Math.min(selected, all.length - 1)]?.focus();
  }, [rows, selected]);

  // a Create that left no draft but a lost answer puts the focus on what was made
  useEffect(() => {
    if (pending) {
      wasPending.current = true;
      return;
    }
    if (!wasPending.current) return;
    wasPending.current = false;
    if (rows.length === 0) (madeList.current ?? empty.current)?.focus();
  }, [pending, rows.length]);

  // a refused Create puts the focus on the first field to fix, else on the draft's heading
  useEffect(() => {
    if (pending || refusal.size === 0) return;
    const marked = detail.current?.querySelector<HTMLElement>('[aria-invalid="true"]');
    (marked ?? detail.current?.querySelector<HTMLElement>('.draft-detail-title'))?.focus();
  }, [refusal, pending]);

  // Keep editing goes back to the selected tile
  useEffect(() => {
    if (leaving) {
      asked.current = true;
    } else if (asked.current) {
      asked.current = false;
      const all = side.current?.querySelectorAll<HTMLElement>('[data-tile]');
      if (all === undefined || all.length === 0) empty.current?.focus();
      else all[selected]?.focus();
    }
  }, [leaving, selected]);

  function change(field: Field, value: string) {
    if (current === undefined) return;
    onRows(
      rows.map((row) => (row.id === current.id ? { ...row, [field]: value } : row)),
      { id: current.id, field },
    );
  }

  function remove(index: number) {
    const next = rows.filter((_, at) => at !== index);
    if (rows[index]?.id === current?.id) {
      setSelectedId(next[Math.min(index, next.length - 1)]?.id ?? null);
    }
    focusTile.current = true;
    onRows(next, null);
  }

  return (
    <>
      <StepHeading>Review the questions</StepHeading>
      <LeftOut dropped={dropped} />
      {/* the region stays mounted, so a screen reader announces the text set after Create */}
      <p role="status" className={summary === null ? 'visually-hidden' : 'form-error'}>
        {summary}
      </p>
      <Made made={made} ref={madeList} />
      {rows.length === 0 ? (
        <div ref={empty} tabIndex={-1}>
          <EmptyState
            title={found > 0 ? 'No questions left to create' : 'No open questions found'}
            hint={
              found > 0
                ? 'Everything that was kept is created.'
                : 'Claude found nothing in this document that is still open.'
            }
          />
        </div>
      ) : (
        <div className="draft-review">
          <div ref={side} className="draft-side">
            <Tiles
              rows={rows}
              selected={selected}
              problems={problems}
              onSelect={(index) => {
                setSelectedId(rows[index]?.id ?? null);
              }}
            />
          </div>
          <div ref={detail} className="draft-pane">
            {current !== undefined && (
              <Detail
                key={current.id}
                row={current}
                number={selected + 1}
                path={path}
                problem={problems.get(current.id) ?? NO_PROBLEM}
                pending={pending}
                onChange={change}
                onRemove={() => {
                  remove(selected);
                }}
              />
            )}
          </div>
        </div>
      )}
      <FormError message={problem} />
      {untitled > 0 && (
        <p id={hintId} className="muted draft-hint">
          {untitled === 1 ? '1 question needs' : `${String(untitled)} questions need`} a title.
        </p>
      )}
      {leaving ? (
        <DiscardPrompt
          message="Discard the found questions?"
          label="Discard found questions"
          onDiscard={onLeave}
          onKeep={onKeep}
        />
      ) : (
        <div className="actions">
          {rows.length > 0 && (
            <Button
              type="submit"
              variant="primary"
              disabled={!canCreate(rows) || pending}
              {...(untitled > 0 ? { 'aria-describedby': hintId } : {})}
            >
              Create {questionCount(rows.length)}
            </Button>
          )}
          <Button type="button" disabled={pending} onClick={onClose}>
            Close
          </Button>
        </div>
      )}
    </>
  );
}
