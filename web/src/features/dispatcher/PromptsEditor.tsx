import { useQuery } from '@tanstack/react-query';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { SaveStatus, type SaveState } from '../settings/SaveStatus';
import { SettingRow } from '../settings/SettingRow';
import { useAskBeforeLeaving, useUnsavedChanges } from '../settings/unsaved';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { FormError } from '../../shared/ui/FormError';
import { useEveryKeyChoices } from '../knownValues/queries';
import { TextSetting } from './controls';
import { GROUP, LABEL } from './labels';
import {
  promptsQuery,
  usePreviewPrompt,
  useResetPrompt,
  useSavePrompt,
  type PromptDto,
  type PromptKind,
} from './queries';
import { Button } from '../../shared/ui/Button';

export const DROP_DRAFT_MESSAGE =
  'The template you changed is dropped when another kind of run opens.';

export const PROMPT_CONFLICT_MESSAGE =
  'The dispatcher configuration changed in the meantime. Reload to see the new version.';

const MESSAGES = { 'version-conflict': PROMPT_CONFLICT_MESSAGE };

const effective = (prompt: PromptDto): string => prompt.template ?? prompt.default;

// The daemon lists every refused part of a template; each one gets its own line.
function templateProblems(error: unknown): string[] {
  if (!(error instanceof ApiProblemError) || error.code !== 'dispatcher-prompt-invalid') return [];
  return error.fields.map((issue) => issue.message);
}

function Preview({ prompt, draft }: { prompt: PromptDto; draft: string }) {
  const [key, setKey] = useState('');
  const preview = usePreviewPrompt();
  const research = prompt.kind === 'research';
  const keys = useEveryKeyChoices([research ? 'questions' : 'tickets']);
  const problems = templateProblems(preview.error);
  return (
    <div className="prompt-preview">
      <h5>{LABEL.prompts.preview}</h5>
      <TextSetting
        label={research ? LABEL.prompts.questionKey : LABEL.prompts.ticketKey}
        hint="Leave empty to use sample values. The text above is previewed, saved or not."
        placeholder={research ? 'ARC-Q0001' : 'ARC-0001'}
        choices={keys}
        marksNew={false}
        short
        value={key}
        onChange={setKey}
      />
      <div>
        <Button
          type="button"
          disabled={preview.isPending}
          onClick={() => {
            preview.mutate({ kind: prompt.kind, key, template: draft });
          }}
        >
          Preview
        </Button>
      </div>
      {problems.length > 0 && (
        <ul className="dispatcher-row-errors" aria-label="Preview problems">
          {problems.map((message) => (
            <li key={message} className="form-error" role="alert">
              {message}
            </li>
          ))}
        </ul>
      )}
      {problems.length === 0 && (
        <FormError message={problemMessage(preview.error, {}, 'Could not render the preview.')} />
      )}
      {preview.data !== undefined && (
        <>
          <pre className="prompt-text" aria-label="Rendered instruction">
            {preview.data.prompt}
          </pre>
          {preview.data.sample && (
            <p className="field-hint muted">
              These are sample values; give a key to use a real one.
            </p>
          )}
          {preview.data.standIns.length > 0 && (
            <p className="field-hint muted">
              Stand-in text for {preview.data.standIns.join(', ')}: there is no data for it yet.
            </p>
          )}
        </>
      )}
    </div>
  );
}

interface Base {
  prompt: PromptDto;
  version: number;
}

function PromptEditor({
  prompt,
  version,
  shown,
  dirtyRef,
}: Base & { shown: boolean; dirtyRef: { current: boolean } }) {
  const [base, setBase] = useState<Base>({ prompt, version });
  const [draft, setDraft] = useState(effective(prompt));
  const [saved, setSaved] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);
  const cursor = useRef<number | null>(null);
  const save = useSavePrompt();
  const reset = useResetPrompt();
  const dirty = draft !== effective(base.prompt);
  useUnsavedChanges(dirty);
  useEffect(() => {
    dirtyRef.current = dirty;
  }, [dirtyRef, dirty]);

  // a version from elsewhere replaces the text only while nothing is being edited
  if ((prompt !== base.prompt || version !== base.version) && !dirty) {
    setBase({ prompt, version });
    setDraft(effective(prompt));
  }
  const behind = version !== base.version;
  const failure = save.error ?? reset.error;
  const problems = templateProblems(failure);

  useLayoutEffect(() => {
    if (cursor.current === null || area.current === null) return;
    area.current.focus();
    area.current.setSelectionRange(cursor.current, cursor.current);
    cursor.current = null;
  }, [draft]);

  function edit(text: string) {
    setDraft(text);
    setSaved(false);
    save.reset();
    reset.reset();
  }

  function insert(name: string) {
    const field = area.current;
    const text = `{{${name}}}`;
    const start = field?.selectionStart ?? draft.length;
    const end = field?.selectionEnd ?? draft.length;
    cursor.current = start + text.length;
    edit(draft.slice(0, start) + text + draft.slice(end));
  }

  function adopt(next: Base) {
    setBase(next);
    setDraft(effective(next.prompt));
    setSaved(true);
  }

  function reload() {
    setBase({ prompt, version });
    setDraft(effective(prompt));
    setSaved(false);
    save.reset();
    reset.reset();
  }

  function submit() {
    const done = {
      onSuccess: (next: { prompt: PromptDto; version: number }) => {
        adopt(next);
      },
    };
    if (draft === base.prompt.default && base.prompt.template !== null) {
      reset.mutate({ kind: prompt.kind, version: base.version }, done);
    } else {
      save.mutate({ kind: prompt.kind, template: draft, version: base.version }, done);
    }
  }

  function dropOwn() {
    reset.mutate(
      { kind: prompt.kind, version: base.version },
      {
        onSuccess: (next) => {
          adopt(next);
        },
      },
    );
  }

  let status: SaveState = 'idle';
  if (save.isPending || reset.isPending) status = 'saving';
  else if (failure) status = 'error';
  else if (dirty) status = 'dirty';
  else if (saved) status = 'saved';
  const label = `${base.prompt.label} ${LABEL.prompts.template}`;
  return (
    <div className="prompt-editor">
      {behind && (
        <p className="form-error" role="alert">
          {PROMPT_CONFLICT_MESSAGE}{' '}
          <Button type="button" onClick={reload}>
            Reload
          </Button>
        </p>
      )}
      <SettingRow
        label={label}
        wide
        hint={
          <>
            {base.prompt.template === null
              ? 'Using the default template.'
              : 'Using an own template.'}
            {dirty && ' Unsaved changes.'}
            {saved && !dirty && ' Saved.'}
          </>
        }
      >
        {(control) => (
          <textarea
            {...control}
            ref={area}
            className="mono prompt-area"
            rows={16}
            spellCheck={false}
            value={draft}
            onChange={(event) => {
              edit(event.target.value);
            }}
          />
        )}
      </SettingRow>
      {problems.length > 0 && (
        <ul className="dispatcher-row-errors" aria-label="Template problems">
          {problems.map((message) => (
            <li key={message} className="form-error" role="alert">
              {message}
            </li>
          ))}
        </ul>
      )}
      {problems.length === 0 && !behind && (
        <FormError message={problemMessage(failure, MESSAGES, 'Could not save the template.')} />
      )}
      <div className="dispatcher-footer">
        <Button
          type="button"
          variant="primary"
          disabled={!dirty || save.isPending || reset.isPending}
          onClick={submit}
        >
          Save template
        </Button>
        <Button
          type="button"
          disabled={base.prompt.template === null || save.isPending || reset.isPending}
          onClick={dropOwn}
        >
          Reset to default
        </Button>
      </div>
      <div className="prompt-help">
        <div>
          <h5>{LABEL.prompts.placeholders}</h5>
          <ul className="prompt-list" aria-label={LABEL.prompts.placeholders}>
            {base.prompt.placeholders.map((placeholder) => (
              <li key={placeholder.name}>
                <Button
                  type="button"
                  className="mono"
                  aria-label={`Insert ${placeholder.name}`}
                  onClick={() => {
                    insert(placeholder.name);
                  }}
                >
                  {`{{${placeholder.name}}}`}
                </Button>
                <span className="muted">{placeholder.description}</span>
              </li>
            ))}
          </ul>
        </div>
        <div>
          <h5>{LABEL.prompts.requiredParts}</h5>
          <p className="field-hint muted">A template without these is refused.</p>
          <ul className="prompt-list" aria-label={LABEL.prompts.requiredParts}>
            {base.prompt.required.map((part) => (
              <li key={part} className="mono">
                {part}
              </li>
            ))}
          </ul>
        </div>
      </div>
      <Preview prompt={base.prompt} draft={draft} />
      {shown && <SaveStatus state={status} />}
    </div>
  );
}

export function PromptsEditor({ hidden }: { hidden: boolean }) {
  const prompts = useQuery(promptsQuery());
  const [kind, setKind] = useState<PromptKind>('work');
  const ask = useAskBeforeLeaving();
  const dirtyRef = useRef(false);
  if (prompts.status === 'pending') {
    return (
      <p className="muted" hidden={hidden}>
        Loading the prompts...
      </p>
    );
  }
  if (prompts.status === 'error') {
    return (
      <p className="form-error" hidden={hidden}>
        Could not load the prompts.
      </p>
    );
  }
  const items = prompts.data.items;
  const current = items.find((item) => item.kind === kind) ?? items[0];
  return (
    <section className="dispatcher-group" aria-label={GROUP.prompts} hidden={hidden}>
      <h4>{GROUP.prompts}</h4>
      <p className="field-hint muted">
        The instruction Claude gets for each kind of run. Placeholders such as {'{{ticketId}}'} are
        filled in per run. Own templates replace the default.
      </p>
      <div className="prompt-kinds" role="group" aria-label={LABEL.prompts.kindOfRun}>
        {items.map((item) => (
          <button
            key={item.kind}
            type="button"
            className="btn"
            aria-pressed={item.kind === current?.kind}
            onClick={() => {
              if (item.kind === current?.kind) return;
              if (dirtyRef.current)
                ask(DROP_DRAFT_MESSAGE, () => {
                  setKind(item.kind);
                });
              else setKind(item.kind);
            }}
          >
            {item.label}
            {item.template !== null && ' (own)'}
          </button>
        ))}
      </div>
      {current !== undefined && (
        <PromptEditor
          key={current.kind}
          prompt={current}
          version={prompts.data.version}
          shown={!hidden}
          dirtyRef={dirtyRef}
        />
      )}
    </section>
  );
}
