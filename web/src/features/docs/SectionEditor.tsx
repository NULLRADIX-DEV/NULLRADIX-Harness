import { useQueryClient } from '@tanstack/react-query';
import { useState, type KeyboardEvent } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { DiscardPrompt } from '../../shared/ui/DiscardPrompt';
import { FormError } from '../../shared/ui/FormError';
import { useToast } from '../../shared/ui/Toast';
import { MarkdownEditor } from '../markdown/lazy';
import { FormDialog } from '../settings/FormDialog';
import { startOf, type EditStart, type EditTarget } from './editTarget';
import { isDocChanged, reloadDocFile, useWriteSection } from './queries';

export const CHANGED = 'The document changed meanwhile.';
const GONE = 'That part is not in the new text any more. Copy your text before closing.';

// The Markdown of a range of lines in a dialog; a save is refused when the document changed.
export function SectionEditor({
  projectId,
  boardId,
  path,
  start,
  target,
  onClose,
}: {
  projectId: string;
  boardId: string;
  path: string;
  start: EditStart;
  target: EditTarget;
  onClose: () => void;
}) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const write = useWriteSection();
  const [opened, setOpened] = useState(start);
  const [text, setText] = useState(start.text);
  const [asking, setAsking] = useState(false);
  const [reloading, setReloading] = useState(false);
  const [reloadProblem, setReloadProblem] = useState<string | null>(null);
  const conflict = isDocChanged(write.error);
  const dirty = text !== opened.text;

  function save() {
    if (write.isPending || conflict) return;
    if (!dirty) {
      onClose();
      return;
    }
    write.mutate(
      {
        projectId,
        boardId,
        path,
        startLine: opened.range.startLine,
        endLine: opened.range.endLine,
        content: text,
        expectedHash: opened.hash,
      },
      { onSuccess: onClose },
    );
  }

  function copy() {
    Promise.resolve()
      .then(() => navigator.clipboard.writeText(text))
      .then(
        () => {
          toast({ message: 'Text copied.' });
        },
        () => {
          toast({ message: 'Could not copy the text.', tone: 'danger' });
        },
      );
  }

  // the newer text replaces the typed one, so it is read first and the section looked up in it
  async function reload() {
    setReloading(true);
    setReloadProblem(null);
    try {
      const fresh = await reloadDocFile(queryClient, projectId, boardId, path);
      const next = startOf(fresh, target);
      if (next === null) {
        setReloadProblem(GONE);
        setAsking(false);
        return;
      }
      setOpened(next);
      setText(next.text);
      setAsking(false);
      write.reset();
    } catch (error) {
      setReloadProblem(problemMessage(error, {}, 'Could not reload the document.'));
      setAsking(false);
    } finally {
      setReloading(false);
    }
  }

  function keys(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      save();
    }
  }

  const problem = conflict ? null : problemMessage(write.error, {}, 'Could not save the section.');
  return (
    <FormDialog
      wide
      title={`Edit ${opened.title}`}
      hint={`Lines ${String(opened.range.startLine)} to ${String(opened.range.endLine)}. Ctrl+Enter saves.`}
      submitLabel="Save"
      ready={!conflict && !reloading}
      pending={write.isPending}
      dirty={dirty}
      onSubmit={save}
      onClose={onClose}
    >
      <MarkdownEditor
        label="Markdown"
        value={text}
        rows={14}
        autoFocus
        images={false}
        readOnly={write.isPending}
        onChange={setText}
        onKeyDown={keys}
      />
      {conflict && (
        <div
          role="presentation"
          onKeyDown={(event) => {
            // Escape answers the question; the dialog must not ask its own
            if (event.key === 'Escape' && asking) {
              event.stopPropagation();
              setAsking(false);
            }
          }}
        >
          {asking ? (
            <DiscardPrompt
              onDiscard={() => {
                void reload();
              }}
              onKeep={() => {
                setAsking(false);
              }}
            />
          ) : (
            <ConflictChoice
              label="Save conflict"
              message={CHANGED}
              reloadLabel="Reload document"
              busy={write.isPending || reloading}
              loaded
              autoFocus
              onReload={() => {
                if (dirty) setAsking(true);
                else void reload();
              }}
              extra={
                <Button type="button" className="small" onClick={copy}>
                  Copy text
                </Button>
              }
            />
          )}
        </div>
      )}
      <FormError message={reloadProblem ?? problem} />
    </FormDialog>
  );
}
