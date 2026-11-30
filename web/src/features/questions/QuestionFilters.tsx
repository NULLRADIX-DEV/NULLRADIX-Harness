import { ORIGINS, linksOf, tagsOf, type OriginKind, type QuestionFilter } from './filter';
import type { Question } from './queries';

function isOrigin(value: string): value is OriginKind {
  return ORIGINS.some(([kind]) => kind === value);
}

// Tag, ticket and origin choices from the questions shown, plus the waiting and researched toggles.
export function QuestionFilters({
  questions,
  value,
  onChange,
}: {
  questions: readonly Question[];
  value: QuestionFilter;
  onChange: (value: QuestionFilter) => void;
}) {
  function set(change: Partial<QuestionFilter>) {
    onChange({ ...value, ...change });
  }
  return (
    <div className="qx-filterbar" role="group" aria-label="Filters">
      <label className="field">
        <span className="visually-hidden">Tag</span>
        <select
          value={value.tag}
          onChange={(event) => {
            set({ tag: event.target.value });
          }}
        >
          <option value="">Tag: all</option>
          {tagsOf(questions).map((tag) => (
            <option key={tag} value={tag}>
              {tag}
            </option>
          ))}
        </select>
      </label>
      <label className="field">
        <span className="visually-hidden">Ticket</span>
        <select
          value={value.link}
          onChange={(event) => {
            set({ link: event.target.value });
          }}
        >
          <option value="">Ticket: all</option>
          {linksOf(questions, value.link).map((key) => (
            <option key={key} value={key}>
              {key}
            </option>
          ))}
        </select>
      </label>
      <label className="field">
        <span className="visually-hidden">Origin</span>
        <select
          value={value.origin}
          onChange={(event) => {
            const origin = event.target.value;
            set({ origin: isOrigin(origin) ? origin : '' });
          }}
        >
          <option value="">Origin: all</option>
          {ORIGINS.map(([kind, label]) => (
            <option key={kind} value={kind}>
              {label}
            </option>
          ))}
        </select>
      </label>
      <button
        type="button"
        className={value.waiting ? 'qx-filter on' : 'qx-filter'}
        aria-pressed={value.waiting}
        onClick={() => {
          set({ waiting: !value.waiting });
        }}
      >
        Waits on something
      </button>
      <button
        type="button"
        className={value.researched ? 'qx-filter on' : 'qx-filter'}
        aria-pressed={value.researched}
        onClick={() => {
          set({ researched: !value.researched });
        }}
      >
        Researched
      </button>
    </div>
  );
}
