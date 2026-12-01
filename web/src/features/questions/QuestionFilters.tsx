import { Select } from '../../shared/ui/Select';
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
        <Select
          value={value.tag}
          options={[
            { value: '', label: 'Tag: all' },
            ...tagsOf(questions).map((tag) => ({ value: tag, label: tag })),
          ]}
          onChange={(tag) => {
            set({ tag });
          }}
        />
      </label>
      <label className="field">
        <span className="visually-hidden">Ticket</span>
        <Select
          value={value.link}
          options={[
            { value: '', label: 'Ticket: all' },
            ...linksOf(questions, value.link).map((key) => ({ value: key, label: key })),
          ]}
          onChange={(link) => {
            set({ link });
          }}
        />
      </label>
      <label className="field">
        <span className="visually-hidden">Origin</span>
        <Select
          value={value.origin}
          options={[
            { value: '', label: 'Origin: all' },
            ...ORIGINS.map(([kind, label]) => ({ value: kind, label })),
          ]}
          onChange={(origin) => {
            set({ origin: isOrigin(origin) ? origin : '' });
          }}
        />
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
