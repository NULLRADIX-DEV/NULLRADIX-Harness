import { useId, useState, type KeyboardEvent } from 'react';
import { Combobox } from '../../shared/ui/Combobox';
import { FieldError } from '../../shared/ui/FormError';
import { CloseIcon } from '../../shared/ui/icons';
import { useTicketLabelChoices } from '../knownValues/queries';
import type { Board } from '../boards/queries';
import { addLabels, removeLabel } from './draftEdit';
import { LABEL_MAX, trimText } from './draftModel';

function sameLabel(a: string, b: string): boolean {
  return a.toLowerCase() === b.toLowerCase();
}

// The labels of a draft as chips; the known labels of the board are suggested, others are new.
export function LabelsField({
  board,
  labels,
  problem,
  onLabels,
}: {
  board: Board;
  labels: readonly string[];
  problem: string | undefined;
  onLabels: (labels: string[]) => void;
}) {
  const labelId = useId();
  const errorId = useId();
  const [text, setText] = useState('');
  const { options, groups, problem: unknown } = useTicketLabelChoices(board.projectId, board.id);
  const open = options?.filter((option) => !labels.some((label) => sameLabel(label, option)));
  // a failed list cannot tell what is new
  const knowing = options !== undefined && unknown === undefined;

  function add(typed: string) {
    onLabels(addLabels(labels, typed));
    setText('');
  }

  // Enter adds what is typed, or does nothing when nothing is typed; it never creates the tickets
  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    if (trimText(text) !== '') add(text);
  }

  return (
    <div className="draft-field">
      <span id={labelId} className="draft-field-label">
        Labels
      </span>
      {labels.length > 0 && (
        <ul className="draft-chips" aria-label="Labels of this ticket">
          {labels.map((label) => {
            const fresh = knowing && !options.some((option) => sameLabel(option, label));
            return (
              <li key={label} className="draft-chip">
                <span>{label}</span>
                {fresh && <span className="draft-chip-new">new</span>}
                <button
                  type="button"
                  className="draft-chip-remove"
                  aria-label={`Remove label ${label}`}
                  onClick={() => {
                    onLabels(removeLabel(labels, label));
                  }}
                >
                  <CloseIcon />
                </button>
              </li>
            );
          })}
        </ul>
      )}
      <Combobox
        aria-labelledby={labelId}
        aria-invalid={problem === undefined ? undefined : true}
        aria-describedby={problem === undefined ? undefined : errorId}
        value={text}
        options={open}
        groups={groups}
        problem={unknown}
        maxLength={LABEL_MAX}
        placeholder="Add a label, then press Enter"
        onChange={setText}
        onChoose={add}
        onKeyDown={onKeyDown}
      />
      <FieldError id={errorId} message={problem} />
    </div>
  );
}
