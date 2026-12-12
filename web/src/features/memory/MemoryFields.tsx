import { useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import { fieldErrors } from '../../shared/api/fieldErrors';
import { FieldError } from '../../shared/ui/FormError';
import { Input } from '../../shared/ui/Input';
import { Select } from '../../shared/ui/Select';
import { boardsQuery } from '../boards/queries';
import { projectsQuery } from '../projects/queries';
import type { MemoryDraft } from './draft';
import { DESCRIPTION_MAX, DETAIL_HINTS } from './details';
import { KIND_LABELS, KINDS } from './filter';
import type { MemoryScope } from './queries';

// The names the daemon gives to the fields of a refusal.
export const FIELD_NAMES: readonly string[] = [
  'title',
  'body',
  'description',
  'why',
  'howToApply',
  'kind',
  'tags',
  'scope',
  'project',
  'board',
  'validFrom',
  'validUntil',
];

const SCOPES: readonly { value: MemoryScope; label: string }[] = [
  { value: 'global', label: 'Global' },
  { value: 'project', label: 'Project' },
  { value: 'board', label: 'Board' },
];

function isScope(value: string): value is MemoryScope {
  return SCOPES.some((scope) => scope.value === value);
}

// The fields of an entry for the create dialog and the edit form; problems show under their field.
export function MemoryFields({
  draft,
  problem,
  onChange,
}: {
  draft: MemoryDraft;
  problem: unknown;
  onChange: (change: Partial<MemoryDraft>) => void;
}) {
  const base = useId();
  const projects = useQuery(projectsQuery());
  const boards = useQuery(boardsQuery());
  const errors = fieldErrors(problem);
  const hints = DETAIL_HINTS[draft.kind];
  // a journal day can be edited but not chosen: only sessions and runs make them
  const kinds = draft.kind === 'journal' ? [...KINDS, draft.kind] : KINDS;
  const name = (field: string) => `${base}-${field}`;
  const invalid = (field: string) => (errors[field] === undefined ? undefined : true);
  const about = (field: string) =>
    errors[field] === undefined ? undefined : `${name(field)}-error`;
  const described = (field: string) => {
    const id = about(field);
    return id === undefined ? {} : { 'aria-describedby': id };
  };

  function pickScope(value: string) {
    if (!isScope(value)) return;
    const projectId = draft.projectId === '' ? (projects.data?.[0]?.id ?? '') : draft.projectId;
    // the first board of the chosen project, not of any project
    const firstBoard = boards.data?.find((board) => board.projectId === projectId)?.id ?? '';
    onChange({
      scope: value,
      projectId,
      boardId: draft.boardId === '' ? firstBoard : draft.boardId,
    });
  }

  return (
    <>
      <label className="field">
        <span>Title</span>
        <input
          value={draft.title}
          autoComplete="off"
          aria-invalid={invalid('title')}
          aria-describedby={about('title')}
          onChange={(event) => {
            onChange({ title: event.target.value });
          }}
        />
      </label>
      <FieldError id={name('title-error')} message={errors['title']} />
      <label className="field">
        <span>Description (one line, for the compact index)</span>
        <input
          value={draft.description}
          autoComplete="off"
          maxLength={DESCRIPTION_MAX}
          aria-invalid={invalid('description')}
          aria-describedby={about('description')}
          onChange={(event) => {
            onChange({ description: event.target.value });
          }}
        />
      </label>
      <FieldError id={name('description-error')} message={errors['description']} />
      <label className="field">
        <span>Body (Markdown)</span>
        <Input
          multiline
          rows={8}
          className="mem-body-input"
          value={draft.body}
          aria-invalid={invalid('body')}
          {...described('body')}
          onChange={(body) => {
            onChange({ body });
          }}
        />
      </label>
      <FieldError id={name('body-error')} message={errors['body']} />
      <label className="field">
        <span>Why (Markdown, optional)</span>
        <Input
          multiline
          rows={3}
          value={draft.why}
          placeholder={hints.why}
          aria-invalid={invalid('why')}
          {...described('why')}
          onChange={(why) => {
            onChange({ why });
          }}
        />
      </label>
      <FieldError id={name('why-error')} message={errors['why']} />
      <label className="field">
        <span>How to apply (Markdown, optional)</span>
        <Input
          multiline
          rows={3}
          value={draft.howToApply}
          placeholder={hints.howToApply}
          aria-invalid={invalid('howToApply')}
          {...described('howToApply')}
          onChange={(howToApply) => {
            onChange({ howToApply });
          }}
        />
      </label>
      <FieldError id={name('howToApply-error')} message={errors['howToApply']} />
      <div className="mem-row">
        <div className="field">
          <span id={name('kind')}>Kind</span>
          <Select
            aria-labelledby={name('kind')}
            aria-invalid={invalid('kind')}
            aria-describedby={about('kind')}
            value={draft.kind}
            options={kinds.map((kind) => ({ value: kind, label: KIND_LABELS[kind] }))}
            onChange={(value) => {
              onChange({ kind: kinds.find((kind) => kind === value) ?? draft.kind });
            }}
          />
        </div>
        <div className="field">
          <span id={name('scope')}>Scope</span>
          <Select
            aria-labelledby={name('scope')}
            aria-invalid={invalid('scope')}
            aria-describedby={about('scope')}
            value={draft.scope}
            options={SCOPES}
            onChange={pickScope}
          />
        </div>
        {draft.scope === 'project' && (
          <div className="field">
            <span id={name('project')}>Project</span>
            <Select
              aria-labelledby={name('project')}
              aria-invalid={invalid('project')}
              aria-describedby={about('project')}
              value={draft.projectId}
              placeholder="Choose a project"
              options={(projects.data ?? []).map((project) => ({
                value: project.id,
                label: `${project.key} ${project.name}`,
              }))}
              onChange={(projectId) => {
                onChange({ projectId });
              }}
            />
          </div>
        )}
        {draft.scope === 'board' && (
          <div className="field">
            <span id={name('board')}>Board</span>
            <Select
              aria-labelledby={name('board')}
              aria-invalid={invalid('board')}
              aria-describedby={about('board')}
              value={draft.boardId}
              placeholder="Choose a board"
              options={(boards.data ?? []).map((board) => ({
                value: board.id,
                label: `${board.projectKey} / ${board.name}`,
              }))}
              onChange={(boardId) => {
                onChange({ boardId });
              }}
            />
          </div>
        )}
      </div>
      <FieldError id={name('kind-error')} message={errors['kind']} />
      <FieldError id={name('scope-error')} message={errors['scope']} />
      <FieldError id={name('project-error')} message={errors['project']} />
      <FieldError id={name('board-error')} message={errors['board']} />
      <label className="field">
        <span>Tags</span>
        <input
          value={draft.tags}
          autoComplete="off"
          placeholder="comma separated"
          aria-invalid={invalid('tags')}
          aria-describedby={about('tags')}
          onChange={(event) => {
            onChange({ tags: event.target.value });
          }}
        />
      </label>
      <FieldError id={name('tags-error')} message={errors['tags']} />
      <label className="mem-always">
        <input
          type="checkbox"
          checked={draft.always}
          onChange={(event) => {
            onChange({ always: event.target.checked });
          }}
        />
        <span>Always, in every run prompt of its scope</span>
      </label>
      <div className="mem-row">
        <label className="field">
          <span>Valid from</span>
          <input
            type="datetime-local"
            value={draft.validFrom}
            aria-invalid={invalid('validFrom')}
            aria-describedby={about('validFrom')}
            onChange={(event) => {
              onChange({ validFrom: event.target.value });
            }}
          />
        </label>
        <label className="field">
          <span>Valid until</span>
          <input
            type="datetime-local"
            value={draft.validUntil}
            aria-invalid={invalid('validUntil')}
            aria-describedby={about('validUntil')}
            onChange={(event) => {
              onChange({ validUntil: event.target.value });
            }}
          />
        </label>
      </div>
      <FieldError id={name('validFrom-error')} message={errors['validFrom']} />
      <FieldError id={name('validUntil-error')} message={errors['validUntil']} />
    </>
  );
}
