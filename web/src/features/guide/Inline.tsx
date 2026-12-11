import { Fragment } from 'react';

// Text where the parts between backticks are code.
export function Inline({ text }: { text: string }) {
  return text.split('`').map((part, at) => (
    <Fragment key={at}>
      {/* the parts at odd places sit between two backticks */}
      {at % 2 === 1 ? <code className="mono">{part}</code> : part}
    </Fragment>
  ));
}
