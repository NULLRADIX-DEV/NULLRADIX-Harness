import { useId, useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { Input } from '../../shared/ui/Input';
import { Modal } from '../board/Modal';
import { splitList } from '../tickets/labels';
import { useCreateQuestion, type QuestionDetail } from './queries';

const MESSAGES: ProblemMessages = {
  'title-empty': 'The question needs a title.',
  'question-ticket-unknown': 'One of the tickets does not exist.',
  'question-ticket-other-project': 'A question is only about tickets of its own project.',
  'ticket-id-invalid': 'Write tickets as keys such as ARC-0007, separated by commas.',
};

type Field = 'title' | 'tickets' | 'other';

// Which field a refusal of the daemon belongs to.
function fieldOf(error: unknown): Field {
  if (!(error instanceof ApiProblemError)) return 'other';
  if (error.code === 'title-empty') return 'title';
  if (error.code.startsWith('question-ticket') || error.code === 'ticket-id-invalid') {
    return 'tickets';
  }
  return 'other';
}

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
  const error = problemMessage(create.error, MESSAGES, 'Could not ask the question.');
  const field = fieldOf(create.error);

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
    <Modal
      labelledBy={titleId}
      onSubmit={submit}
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
          aria-invalid={field === 'title' && error !== null}
          onChange={(event) => {
            setTitle(event.target.value);
          }}
        />
      </label>
      {field === 'title' && <FormError message={error} />}
      <label className="field">
        <span>Description</span>
        <Input multiline rows={4} value={description} onChange={setDescription} />
      </label>
      <label className="field">
        <span>Tickets</span>
        <input
          className="mono"
          value={tickets}
          placeholder={`${projectKey}-0007, ...`}
          autoComplete="off"
          spellCheck={false}
          aria-invalid={field === 'tickets' && error !== null}
          onChange={(event) => {
            setTickets(event.target.value);
          }}
        />
      </label>
      {field === 'tickets' && <FormError message={error} />}
      <label className="field">
        <span>Occasion</span>
        <input
          value={occasion}
          autoComplete="off"
          onChange={(event) => {
            setOccasion(event.target.value);
          }}
        />
      </label>
      <label className="field">
        <span>Tags</span>
        <input
          value={tags}
          placeholder="comma separated"
          autoComplete="off"
          onChange={(event) => {
            setTags(event.target.value);
          }}
        />
      </label>
      {field === 'other' && <FormError message={error} />}
      {asking ? (
        <div role="alertdialog" aria-label="Discard input" className="actions">
          <span>Discard the input?</span>
          <Button type="button" variant="danger" onClick={onClose}>
            Discard
          </Button>
          <Button
            type="button"
            autoFocus
            onClick={() => {
              setAsking(false);
            }}
          >
            Keep editing
          </Button>
        </div>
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
    </Modal>
  );
}
