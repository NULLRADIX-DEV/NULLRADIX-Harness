import { useId, useState, type SubmitEvent } from 'react';
import { isVersionConflict } from '../../shared/api/errors';
import { Button } from '../../shared/ui/Button';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { FormError } from '../../shared/ui/FormError';
import { Input } from '../../shared/ui/Input';
import { Combobox } from '../../shared/ui/Combobox';
import { useQuestionTagChoices } from '../knownValues/queries';
import { splitList } from '../tickets/labels';
import { problemField, questionProblem } from './messages';
import { useUpdateQuestion, type Question, type QuestionDetail } from './queries';

const FIELDS: readonly string[] = ['title', 'description', 'occasion', 'tags'];

interface Fields {
  title: string;
  description: string;
  occasion: string;
  tags: string;
}

function fieldsOf(question: Question): Fields {
  return {
    title: question.title,
    description: question.description,
    occasion: question.occasion ?? '',
    tags: question.tags.join(', '),
  };
}

// Only what the person changed since opening; the rest stays as another tab may have saved it.
function patchOf(opened: Fields, now: Fields) {
  const occasion = now.occasion.trim();
  return {
    ...(now.title.trim() === opened.title.trim() ? {} : { title: now.title.trim() }),
    ...(now.description === opened.description ? {} : { description: now.description }),
    ...(occasion === opened.occasion.trim() ? {} : { occasion: occasion === '' ? null : occasion }),
    ...(now.tags === opened.tags ? {} : { tags: splitList(now.tags) }),
  };
}

// Edits title, description, occasion and tags at the version the form was opened on.
export function QuestionEditForm({
  detail,
  onDone,
}: {
  detail: QuestionDetail;
  onDone: () => void;
}) {
  const question = detail.question;
  const tagsId = useId();
  const knownTags = useQuestionTagChoices(question.projectId);
  const [opened, setOpened] = useState(() => ({
    version: question.version,
    fields: fieldsOf(question),
  }));
  const [fields, setFields] = useState(opened.fields);
  const update = useUpdateQuestion();
  const conflict = isVersionConflict(update.error);
  const error = conflict ? null : questionProblem(update.error, 'Could not save the question.');
  const field = problemField(update.error);

  function edit(change: Partial<Fields>) {
    setFields((previous) => ({ ...previous, ...change }));
  }

  function save(version: number) {
    const patch = patchOf(opened.fields, fields);
    if (Object.keys(patch).length === 0) {
      onDone();
      return;
    }
    update.mutate({ key: question.key, version, patch }, { onSuccess: onDone });
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (fields.title.trim() === '' || update.isPending) return;
    save(opened.version);
  }

  function reload() {
    const newest = { version: question.version, fields: fieldsOf(question) };
    setOpened(newest);
    setFields(newest.fields);
    update.reset();
  }

  function at(name: string) {
    return field === name ? <FormError message={error} /> : null;
  }
  const elsewhere = field === null || !FIELDS.includes(field);

  return (
    <form className="qx-edit" aria-label="Edit the question" onSubmit={submit}>
      <label className="field">
        <span>Title</span>
        <Input
          value={fields.title}
          aria-invalid={field === 'title'}
          onChange={(title) => {
            edit({ title });
          }}
        />
      </label>
      {at('title')}
      <label className="field">
        <span>Description</span>
        <Input
          multiline
          rows={4}
          value={fields.description}
          aria-invalid={field === 'description'}
          onChange={(description) => {
            edit({ description });
          }}
        />
      </label>
      {at('description')}
      <label className="field">
        <span>Occasion</span>
        <Input
          value={fields.occasion}
          aria-invalid={field === 'occasion'}
          onChange={(occasion) => {
            edit({ occasion });
          }}
        />
      </label>
      {at('occasion')}
      <label className="field">
        <span id={tagsId}>Tags</span>
        <Combobox
          aria-labelledby={tagsId}
          value={fields.tags}
          options={knownTags.options}
          problem={knownTags.problem}
          separator=","
          placeholder="comma separated"
          aria-invalid={field === 'tags' ? true : undefined}
          onChange={(tags) => {
            edit({ tags });
          }}
        />
      </label>
      {at('tags')}
      {elsewhere && <FormError message={error} />}
      {conflict ? (
        <ConflictChoice
          label="Save conflict"
          message={`${question.key} changed in the meantime, for example by a new research. Your edit is not saved yet.`}
          reloadLabel="Reload"
          busy={update.isPending}
          loaded={question.version !== opened.version}
          onReload={reload}
          onKeep={() => {
            save(question.version);
          }}
        />
      ) : (
        <div className="qx-actions">
          <Button type="button" className="small" disabled={update.isPending} onClick={onDone}>
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            className="small"
            disabled={update.isPending || fields.title.trim() === ''}
          >
            Save
          </Button>
        </div>
      )}
    </form>
  );
}
