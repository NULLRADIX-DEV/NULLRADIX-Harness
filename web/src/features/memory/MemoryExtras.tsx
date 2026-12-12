import { Link } from 'react-router';
import { MarkdownView } from '../markdown/lazy';
import { ORIGIN_LABELS, parseOrigin } from './details';
import type { Memory } from './queries';

// Where the entry was written: a session links to its page, the others stay text.
function OriginText({ originRef }: { originRef: string }) {
  const origin = parseOrigin(originRef);
  if (origin === null) return <span className="mono">{originRef}</span>;
  const label = ORIGIN_LABELS[origin.kind];
  if (origin.kind === 'session') {
    return (
      <Link to={`/sessions/${encodeURIComponent(origin.id)}`}>
        {label} <span className="mono">{origin.id}</span>
      </Link>
    );
  }
  return (
    <>
      {label} <span className="mono">{origin.id}</span>
    </>
  );
}

// The description, the why and the how to apply of an entry, and what wrote it; nothing if none.
export function MemoryExtras({ memory }: { memory: Memory }) {
  const { description, why, howToApply, originRef } = memory;
  if (description == null && why == null && howToApply == null && originRef == null) return null;
  const base = `mem-extra-${memory.id}`;
  return (
    <div className="mem-extras">
      {why != null && (
        <section aria-labelledby={`${base}-why`}>
          <h3 id={`${base}-why`} className="mem-extra-title">
            Why
          </h3>
          <MarkdownView source={why} diagramTitle={memory.title} />
        </section>
      )}
      {howToApply != null && (
        <section aria-labelledby={`${base}-how`}>
          <h3 id={`${base}-how`} className="mem-extra-title">
            How to apply
          </h3>
          <MarkdownView source={howToApply} diagramTitle={memory.title} />
        </section>
      )}
      {(description != null || originRef != null) && (
        <dl className="mem-facts">
          {description != null && (
            <>
              <dt>Description</dt>
              <dd>{description}</dd>
            </>
          )}
          {originRef != null && (
            <>
              <dt>Written by</dt>
              <dd>
                <OriginText originRef={originRef} />
              </dd>
            </>
          )}
        </dl>
      )}
    </div>
  );
}
