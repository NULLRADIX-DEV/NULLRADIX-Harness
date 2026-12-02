import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { DiscardPrompt } from '../../shared/ui/DiscardPrompt';
import { FormError } from '../../shared/ui/FormError';
import { Input } from '../../shared/ui/Input';
import { Combobox } from '../../shared/ui/Combobox';
import { useKeyChoices, useQuestionTagChoices } from '../knownValues/queries';
import { Dialog } from '../../shared/ui/Dialog';
import { splitList } from '../tickets/labels';
import { problemField, questionProblem } from './messages';
import { useCreateQuestion, type QuestionDetail } from './queries';

const FIELDS: readonly string[] = ['title', 'description', 'tickets', 'occasion', 'tags'];

// Asks a question in a project; asked from a ticket, the ticket waits until it is decided.
export function AskQuestionDialog({
  projectId,
  projectKey,
  ticketKey,
  onClose,
  onCreated,
}: {
  projectId: string;
  projectKey: string;
  ticketKey?: string;
  onClose: () => void;
  onCreated: (detail: QuestionDetail) => void;
}) {
  const titleId = useId();
  const ticketsId = useId();
  const knownTickets = useKeyChoices(projectId, ['tickets']);
  const tagsId = useId();
  const knownTags = useQuestionTagChoices(projectId);
  const initialOccasion = ticketKey === undefined ? '' : `Ticket ${ticketKey}`;
  const initialTickets = ticketKey ?? '';
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [tickets, setTickets] = useState(initialTickets);
  const [occasion, setOccasion] = useState(initialOccasion);
  const [tags, setTags] = useState('');
  const [asking, setAsking] = useState(false);
  const create = useCreateQuestion();
  const dirty =
    title.trim() !== '' ||
    description.trim() !== '' ||
    tags.trim() !== '' ||
    tickets !== initialTickets ||
    occasion !== initialOccasion;
  const error = questionProblem(create.error, 'Could not ask the question.');
  const field = problemField(create.error);
  const elsewhere = field === null || !FIELDS.includes(field);
  function at(name: string) {
    return field === name ? <FormError message={error} /> : null;
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (title.trim() === '' || create.isPending) return;
    const trimmed = occasion.trim();
    create.mutate(
      {
        projectId,
        input: {
          title: title.trim(),
          ...(description.trim() === '' ? {} : { description }),
          ...(trimmed === '' ? {} : { occasion: trimmed }),
          tags: splitList(tags),
          tickets: splitList(tickets),
        },
      },
      { onSuccess: onCreated },
    );
  }

  function cancel() {
    if (create.isPending) return;
    if (dirty) setAsking(true);
    else onClose();
  }

  return (
    <Dialog
      labelledBy={titleId}
      onSubmit={submit}
      onBackdrop={cancel}
      onEscape={() => {
        if (asking) setAsking(false);
        else cancel();
      }}
    >
      <h2 id={titleId}>
        {ticketKey === undefined ? `New question in ${projectKey}` : `Ask about ${ticketKey}`}
      </h2>
      <p className="muted">The tickets it is about wait until a person decides it.</p>
      <label className="field">
        <span>Title</span>
        <input
          value={title}
          autoComplete="off"
          aria-invalid={field === 'title'}
          onChange={(event) => {
            setTitle(event.target.value);
          }}
        />
      </label>
      {at('title')}
      <label className="field">
        <span>Description</span>
        <Input
          multiline
          rows={4}
          value={description}
          aria-invalid={field === 'description'}
          onChange={setDescription}
        />
      </label>
      {at('description')}
      <label className="field">
        <span id={ticketsId}>Tickets</span>
        <Combobox
          aria-labelledby={ticketsId}
          className="mono"
          value={tickets}
          options={knownTickets.options}
          hints={knownTickets.hints}
          problem={knownTickets.problem}
          marksNew={false}
          separator=","
          placeholder={`${projectKey}-0007, ...`}
          aria-invalid={field === 'tickets' ? true : undefined}
          onChange={setTickets}
        />
      </label>
      {at('tickets')}
      <label className="field">
        <span>Occasion</span>
        <input
          value={occasion}
          autoComplete="off"
          aria-invalid={field === 'occasion'}
          onChange={(event) => {
            setOccasion(event.target.value);
          }}
        />
      </label>
      {at('occasion')}
      <label className="field">
        <span id={tagsId}>Tags</span>
        <Combobox
          aria-labelledby={tagsId}
          value={tags}
          options={knownTags.options}
          problem={knownTags.problem}
          separator=","
          placeholder="comma separated"
          aria-invalid={field === 'tags' ? true : undefined}
          onChange={setTags}
        />
      </label>
      {at('tags')}
      {elsewhere && <FormError message={error} />}
      {asking ? (
        <DiscardPrompt
          onDiscard={onClose}
          onKeep={() => {
            setAsking(false);
          }}
        />
      ) : (
        <div className="actions">
          <Button
            type="submit"
            variant="primary"
            disabled={create.isPending || title.trim() === ''}
          >
            Ask
          </Button>
          <Button type="button" disabled={create.isPending} onClick={cancel}>
            Cancel
          </Button>
        </div>
      )}
    </Dialog>
  );
}
