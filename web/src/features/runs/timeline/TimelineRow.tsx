import { memo, useId, useState, type ReactNode } from 'react';
import { formatCost, formatDuration, formatTokens } from '../format';
import { MarkdownView } from '../../markdown/lazy';
import { DiffView } from './DiffView';
import { toolLabel } from './build';
import type { StepUsage, TimelineItem } from './model';

type Item<K extends TimelineItem['kind']> = Extract<TimelineItem, { kind: K }>;

// Text longer than this is cut until asked for.
export const CLAMP_LINES = 12;
export const CLAMP_CHARS = 1200;
// Characters of a tool result drawn before the rest is asked for.
export const RESULT_CHARS = 4000;

interface RowProps<K extends TimelineItem['kind']> {
  item: Item<K>;
  open: boolean;
  onToggle: (key: string) => void;
}

function isLong(text: string): boolean {
  return text.split('\n').length > CLAMP_LINES || text.length > CLAMP_CHARS;
}

function Tokens({ usage }: { usage: StepUsage | null }) {
  if (usage === null) return null;
  return (
    <span className="rt-meta muted" title="Tokens of this message">
      {`${formatTokens(usage.input)} in, ${formatTokens(usage.output)} out`}
    </span>
  );
}

function Head({
  open,
  controls,
  onToggle,
  children,
}: {
  open: boolean;
  controls: string;
  onToggle: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className="rt-head"
      aria-expanded={open}
      aria-controls={controls}
      onClick={onToggle}
    >
      <span className="rt-caret" aria-hidden="true" data-open={open}>
        {'\u25b8'}
      </span>
      {children}
    </button>
  );
}

// A message of the agent, or of whoever gave it work; a long one is cut until opened.
function Prose({
  item,
  open,
  onToggle,
  label,
}: RowProps<'say' | 'prompt'> & { label: string | null }) {
  const bodyId = useId();
  const long = isLong(item.text);
  return (
    <div className="rt-prose">
      {label !== null && <span className="rt-label muted">{label}</span>}
      <div id={bodyId} className={long && !open ? 'rt-text clamped' : 'rt-text'}>
        {item.text}
      </div>
      <Tokens usage={item.usage} />
      {long && (
        <button
          type="button"
          className="btn small"
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={() => {
            onToggle(item.key);
          }}
        >
          {open ? 'Show less' : 'Show all'}
        </button>
      )}
    </div>
  );
}

// A message of the team channel, compact and apart from the steps of the agent.
function TeamNote({ item, open, onToggle }: RowProps<'team'>) {
  const bodyId = useId();
  const long = isLong(item.text);
  return (
    <div className={item.own ? 'rt-note own' : 'rt-note'}>
      <span className="rt-label muted">
        {item.own ? `${item.from} to ${item.to}, this run` : `${item.from} to ${item.to}`}
      </span>
      <div id={bodyId} className={long && !open ? 'rt-note-body clamped' : 'rt-note-body'}>
        <MarkdownView source={item.text} />
      </div>
      {long && (
        <button
          type="button"
          className="btn small"
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={() => {
            onToggle(item.key);
          }}
        >
          {open ? 'Show less' : 'Show all'}
        </button>
      )}
    </div>
  );
}

function Thinking({ item, open, onToggle }: RowProps<'thinking'>) {
  const bodyId = useId();
  if (item.text.trim() === '') return <div className="rt-quiet muted">Thought</div>;
  return (
    <div className="rt-thinking">
      <Head
        open={open}
        controls={bodyId}
        onToggle={() => {
          onToggle(item.key);
        }}
      >
        <span className="rt-name muted">Thought</span>
        <Tokens usage={item.usage} />
      </Head>
      {open && (
        <div id={bodyId} className="rt-body">
          <div className="rt-text muted">{item.text}</div>
        </div>
      )}
    </div>
  );
}

function pretty(input: unknown): string {
  return typeof input === 'string' ? input : JSON.stringify(input, null, 2);
}

function command(input: unknown): string | null {
  if (input === null || typeof input !== 'object') return null;
  const value = (input as Record<string, unknown>)['command'];
  return typeof value === 'string' ? value : null;
}

function Result({ text, failed }: { text: string; failed: boolean }) {
  const [all, setAll] = useState(false);
  const cut = !all && text.length > RESULT_CHARS;
  return (
    <section aria-label="Result">
      <h5>Result</h5>
      <pre className={failed ? 'rt-code error' : 'rt-code'}>
        {text.trim() === '' ? '(no output)' : cut ? text.slice(0, RESULT_CHARS) : text}
      </pre>
      {cut && (
        <button
          type="button"
          className="btn small"
          onClick={() => {
            setAll(true);
          }}
        >
          {`Show all ${String(text.length)} characters`}
        </button>
      )}
    </section>
  );
}

function ToolBody({ item, id }: { item: Item<'tool'>; id: string }) {
  const shell = command(item.input);
  return (
    <div id={id} className="rt-body">
      {item.diffs.length > 0 ? (
        item.diffs.map((diff, index) => <DiffView key={index} diff={diff} />)
      ) : (
        <section aria-label="Input">
          <h5>Input</h5>
          <pre className="rt-code">{shell ?? pretty(item.input)}</pre>
        </section>
      )}
      {item.result === null ? (
        <p className="muted">No result yet.</p>
      ) : (
        <Result text={item.result.text} failed={item.result.isError} />
      )}
    </div>
  );
}

function Tool({ item, open, onToggle }: RowProps<'tool'>) {
  const bodyId = useId();
  const failed = item.result?.isError === true;
  const added = item.diffs.reduce((sum, diff) => sum + diff.added, 0);
  const removed = item.diffs.reduce((sum, diff) => sum + diff.removed, 0);
  return (
    <div className={failed ? 'rt-tool failed' : 'rt-tool'}>
      <Head
        open={open}
        controls={bodyId}
        onToggle={() => {
          onToggle(item.key);
        }}
      >
        <span className="rt-name">{toolLabel(item.name)}</span>
        {item.summary !== '' && <span className="rt-summary mono">{item.summary}</span>}
        {item.diffs.length > 0 && (
          <span className="rt-counts mono">
            <span className="rt-add">+{String(added)}</span>{' '}
            <span className="rt-del">-{String(removed)}</span>
          </span>
        )}
        {failed && <span className="rt-state error">Failed</span>}
        {item.result === null && <span className="rt-state">No result yet</span>}
        {item.durationMs !== null && (
          <span className="rt-meta muted">{formatDuration(item.durationMs)}</span>
        )}
        <Tokens usage={item.usage} />
      </Head>
      {open && <ToolBody item={item} id={bodyId} />}
    </div>
  );
}

function Done({ item }: { item: Item<'done'> }) {
  const facts = [
    item.turns !== null ? `${String(item.turns)} turns` : null,
    item.durationMs !== null ? formatDuration(item.durationMs) : null,
    item.costUsd !== null ? formatCost(item.costUsd) : null,
  ].filter((fact): fact is string => fact !== null);
  return (
    <div className={item.ok ? 'rt-done' : 'rt-done failed'}>
      <span className="rt-name">{item.ok ? 'Done' : 'Ended with an error'}</span>
      {facts.length > 0 && <span className="muted">{facts.join(' \u00b7 ')}</span>}
      {!item.ok && item.text !== '' && <span className="rt-failure">{item.text}</span>}
    </div>
  );
}

// One step of the timeline; the parent places it.
export const TimelineRow = memo(function TimelineRow({
  item,
  open,
  onToggle,
}: RowProps<TimelineItem['kind']>) {
  switch (item.kind) {
    case 'say':
      return <Prose item={item} open={open} onToggle={onToggle} label={null} />;
    case 'prompt':
      return <Prose item={item} open={open} onToggle={onToggle} label="Prompt" />;
    case 'thinking':
      return <Thinking item={item} open={open} onToggle={onToggle} />;
    case 'tool':
      return <Tool item={item} open={open} onToggle={onToggle} />;
    case 'start':
      return <div className="rt-quiet muted">{`Claude starts (${item.model})`}</div>;
    case 'done':
      return <Done item={item} />;
    case 'team':
      return <TeamNote item={item} open={open} onToggle={onToggle} />;
    case 'raw':
      return <pre className={item.stderr ? 'rt-raw error' : 'rt-raw'}>{item.text}</pre>;
  }
});
