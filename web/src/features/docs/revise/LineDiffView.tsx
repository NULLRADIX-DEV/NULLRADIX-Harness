import { fold, hasChange, lineDiff } from './lineDiff';

// Unchanged lines kept on each side of the change.
const KEEP = 3;

const SIGNS = { same: ' ', removed: '-', added: '+' } as const;

// The original lines against the proposal; a sign leads each line, so colour is not the only cue.
export function LineDiffView({ original, proposal }: { original: string; proposal: string }) {
  const rows = lineDiff(original, proposal);
  if (!hasChange(rows))
    return <p className="muted revise-nochange">The proposal changes nothing.</p>;
  return (
    <pre className="revise-diff" role="region" aria-label="Changes" tabIndex={0}>
      {fold(rows, KEEP).map((row, index) =>
        row.kind === 'folded' ? (
          // the lines repeat; their place in the diff is their identity
          <span key={`${String(index)}:folded`} className="revise-line is-folded">
            {`  ... ${String(row.count)} unchanged lines\n`}
          </span>
        ) : (
          <span key={`${String(index)}:${row.text}`} className={`revise-line is-${row.kind}`}>
            {`${SIGNS[row.kind]} ${row.text}\n`}
          </span>
        ),
      )}
    </pre>
  );
}
