import { useId } from 'react';
import { FieldError } from '../../shared/ui/FormError';
import { setAfter, wouldCycle } from './draftEdit';
import { hasTitle, type DraftRow } from './draftModel';

// The other drafts as a checklist of what this one must wait for; a cycle cannot be checked.
export function DependsField({
  rows,
  index,
  problem,
  onRows,
}: {
  rows: readonly DraftRow[];
  index: number;
  problem: string | undefined;
  onRows: (rows: DraftRow[]) => void;
}) {
  const labelId = useId();
  const errorId = useId();
  const row = rows[index];
  const others = rows.flatMap((other, at) => (at === index ? [] : [{ other, at }]));
  const first = others[0]?.at;
  return (
    <div
      className="draft-field"
      role="group"
      aria-labelledby={labelId}
      aria-describedby={problem === undefined ? undefined : errorId}
    >
      <span id={labelId} className="draft-field-label">
        Must be done after
      </span>
      {others.length === 0 ? (
        <p className="muted draft-none">There are no other tickets.</p>
      ) : (
        <ul className="draft-after">
          {others.map(({ other, at }) => {
            const checked = row?.dependsOn.includes(at) === true;
            const cycle = !checked && wouldCycle(rows, index, at);
            const noteId = `${errorId}-cycle-${String(at)}`;
            return (
              <li key={other.id}>
                <label className="option-row draft-after-row">
                  <input
                    type="checkbox"
                    checked={checked}
                    // focusable on purpose: the reason is read with the box
                    aria-disabled={cycle ? true : undefined}
                    aria-describedby={cycle ? noteId : undefined}
                    aria-invalid={problem !== undefined && at === first ? true : undefined}
                    onChange={(event) => {
                      if (cycle) return;
                      onRows(setAfter(rows, index, at, event.target.checked));
                    }}
                  />
                  <span>
                    #{at + 1}{' '}
                    {hasTitle(other) ? other.title : <span className="muted">Untitled</span>}
                  </span>
                </label>
                {cycle && (
                  <p id={noteId} className="muted draft-cycle">
                    This would make a cycle with #{at + 1}
                  </p>
                )}
              </li>
            );
          })}
        </ul>
      )}
      <FieldError id={errorId} message={problem} />
    </div>
  );
}
