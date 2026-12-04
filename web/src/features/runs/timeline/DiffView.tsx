import { useState } from 'react';
import type { DiffLineKind, FileDiff } from './diff';

// Lines of a diff drawn before the rest is asked for.
export const DIFF_LINES = 200;

const SIGN: Record<DiffLineKind, string> = { add: '+', del: '-', ctx: ' ' };

// One file's change, from the input of the call that made it.
export function DiffView({ diff }: { diff: FileDiff }) {
  const [all, setAll] = useState(false);
  const shown = all ? diff.lines : diff.lines.slice(0, DIFF_LINES);
  const rest = diff.lines.length - shown.length;
  return (
    <div className="rt-diff" role="group" aria-label={`Diff of ${diff.path}`}>
      <div className="rt-diff-head mono">
        <span className="rt-diff-path">{diff.path}</span>
        {diff.whole && <span className="muted">whole file</span>}
        <span className="rt-add">+{String(diff.added)}</span>
        <span className="rt-del">-{String(diff.removed)}</span>
      </div>
      <pre className="rt-diff-lines">
        {shown.map((line, index) => (
          <span key={index} className={`rt-diff-line ${line.kind}`}>
            <span className="rt-sign">{SIGN[line.kind]}</span>
            {line.text}
            {'\n'}
          </span>
        ))}
      </pre>
      {rest > 0 && (
        <button
          type="button"
          className="btn small"
          onClick={() => {
            setAll(true);
          }}
        >
          {`Show ${String(rest)} more lines`}
        </button>
      )}
    </div>
  );
}
