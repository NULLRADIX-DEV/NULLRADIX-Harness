import { useId, type Ref } from 'react';
import { FieldError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { Input } from '../../shared/ui/Input';
import type { Board } from '../boards/queries';
import { ACCEPTANCE_QUESTION } from '../board/messages';
import { DependsField } from './DependsField';
import { changeRow, type RowChange } from './draftEdit';
import { TITLE_MAX, hasTitle, type DraftRow } from './draftModel';
import { LabelsField } from './LabelsField';
import { StepsField } from './StepsField';

const PLACED = new Set(['title', 'description', 'acceptance', 'steps', 'labels', 'dependsOn']);
const TITLE_MISSING = 'Give the ticket a title.';

// The fields of the selected draft; every edit names the field it changed.
export function DraftDetail({
  board,
  rows,
  index,
  problems,
  pending,
  titleRef,
  onEdit,
  onRemove,
}: {
  board: Board;
  rows: readonly DraftRow[];
  index: number;
  // the messages the daemon gave this draft, by field
  problems: ReadonlyMap<string, string>;
  pending: boolean;
  titleRef: Ref<HTMLInputElement>;
  onEdit: (rows: DraftRow[], field: string) => void;
  onRemove: () => void;
}) {
  const headingId = useId();
  const errorId = useId();
  const row = rows[index];
  if (row === undefined) return null;
  const number = index + 1;
  const titleProblem = problems.get('title') ?? (hasTitle(row) ? undefined : TITLE_MISSING);
  const unplaced = [...problems].filter(([field]) => !PLACED.has(field));
  const change = (field: string, patch: RowChange) => {
    onEdit(changeRow(rows, index, patch), field);
  };
  const aria = (field: string, message: string | undefined) =>
    message === undefined
      ? {}
      : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-${field}` };

  return (
    <section className="draft-detail" aria-labelledby={headingId}>
      <div className="draft-detail-head">
        <h4 id={headingId} className="draft-detail-title" tabIndex={-1}>
          Ticket #{number}
        </h4>
        <IconButton
          icon="remove"
          label={`Remove draft #${String(number)}`}
          disabled={pending}
          onClick={onRemove}
        />
      </div>
      <fieldset className="draft-fields" disabled={pending}>
        {unplaced.map(([field, message]) => (
          <p key={field} className="form-error" role="alert">
            {message}
          </p>
        ))}
        <label className="field">
          <span>Title</span>
          <input
            ref={titleRef}
            value={row.title}
            maxLength={TITLE_MAX}
            aria-required="true"
            autoComplete="off"
            {...aria('title', titleProblem)}
            onChange={(event) => {
              change('title', { title: event.target.value });
            }}
          />
        </label>
        <FieldError id={`${errorId}-title`} message={titleProblem} />
        <label className="field">
          <span>Description</span>
          <Input
            multiline
            rows={6}
            {...aria('description', problems.get('description'))}
            value={row.description}
            onChange={(text) => {
              change('description', { description: text });
            }}
          />
        </label>
        <FieldError id={`${errorId}-description`} message={problems.get('description')} />
        <label className="field">
          <span>Acceptance</span>
          <Input
            multiline
            rows={4}
            placeholder={ACCEPTANCE_QUESTION}
            {...aria('acceptance', problems.get('acceptance'))}
            value={row.acceptance}
            onChange={(text) => {
              change('acceptance', { acceptance: text });
            }}
          />
        </label>
        <FieldError id={`${errorId}-acceptance`} message={problems.get('acceptance')} />
        <StepsField
          steps={row.steps}
          problem={problems.get('steps')}
          onSteps={(steps) => {
            change('steps', { steps });
          }}
        />
        <LabelsField
          board={board}
          labels={row.labels}
          problem={problems.get('labels')}
          onLabels={(labels) => {
            change('labels', { labels });
          }}
        />
        <DependsField
          rows={rows}
          index={index}
          problem={problems.get('dependsOn')}
          onRows={(next) => {
            onEdit(next, 'dependsOn');
          }}
        />
      </fieldset>
    </section>
  );
}
