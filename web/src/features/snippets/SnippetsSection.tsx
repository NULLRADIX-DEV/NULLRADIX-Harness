import { useQuery } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { SNIPPET_LABEL } from './labels';
import { useSectionLabel } from '../settings/sectionContext';
import { useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { snippetId } from '../../shared/lib/snippets';
import { FormError } from '../../shared/ui/FormError';
import {
  snippetsQuery,
  useCreateSnippet,
  useDeleteSnippet,
  useUpdateSnippet,
  type Snippet,
} from './queries';
import './snippets.css';
import '../settings/listRows.css';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { Panel } from '../../shared/ui/Panel';
import { FormDialog } from '../settings/FormDialog';
import { useOpenedItem } from '../settings/openedItem';

const NAME_MAX = 100;

const MESSAGES = {
  'version-conflict': 'This snippet changed in the meantime. The list is up to date now.',
  'snippet-not-found': 'This snippet no longer exists.',
  'snippet-exists': 'A snippet with this id exists already.',
  'snippet-id-invalid': 'The name does not give a usable id.',
  'snippet-name-invalid': `Give the snippet a name of at most ${String(NAME_MAX)} characters.`,
  'snippet-too-large': 'The style text is larger than 64 KiB.',
};

function SnippetFields({
  name,
  css,
  onName,
  onCss,
}: {
  name: string;
  css: string;
  onName: (name: string) => void;
  onCss: (css: string) => void;
}) {
  return (
    <>
      <label className="field">
        <span>{SNIPPET_LABEL.name}</span>
        <input
          value={name}
          maxLength={NAME_MAX}
          autoComplete="off"
          onChange={(event) => {
            onName(event.target.value);
          }}
        />
      </label>
      <label className="field">
        <span>{SNIPPET_LABEL.style}</span>
        <textarea
          className="snippet-content"
          value={css}
          spellCheck={false}
          placeholder="a { color: red; }"
          onChange={(event) => {
            onCss(event.target.value);
          }}
        />
      </label>
    </>
  );
}

function CreateDialog({ taken, onClose }: { taken: readonly string[]; onClose: () => void }) {
  const [name, setName] = useState('');
  const [css, setCss] = useState('');
  const create = useCreateSnippet();
  return (
    <FormDialog
      title={SNIPPET_LABEL.create}
      submitLabel="Add snippet"
      wide
      ready={name.trim() !== ''}
      pending={create.isPending}
      dirty={name !== '' || css !== ''}
      onSubmit={() => {
        create.mutate(
          { id: snippetId(name, taken), name: name.trim(), css },
          { onSuccess: onClose },
        );
      }}
      onClose={onClose}
    >
      <SnippetFields name={name} css={css} onName={setName} onCss={setCss} />
      <FormError message={problemMessage(create.error, MESSAGES, 'Could not add the snippet.')} />
    </FormDialog>
  );
}

function EditDialog({ item: latest, onClose }: { item: Snippet; onClose: () => void }) {
  const [item, refused] = useOpenedItem(latest);
  const [name, setName] = useState(item.name);
  const [css, setCss] = useState(item.css);
  const update = useUpdateSnippet();
  const changed = name.trim() !== item.name || css !== item.css;
  return (
    <FormDialog
      title={`Edit ${item.name}`}
      submitLabel="Save"
      wide
      ready={name.trim() !== '' && changed}
      pending={update.isPending}
      dirty={name !== item.name || css !== item.css}
      onSubmit={() => {
        update.mutate(
          {
            id: item.id,
            version: item.version,
            ...(name.trim() !== item.name && { name: name.trim() }),
            ...(css !== item.css && { css }),
          },
          { onSuccess: onClose, onError: refused },
        );
      }}
      onClose={onClose}
    >
      <SnippetFields name={name} css={css} onName={setName} onCss={setCss} />
      <FormError message={problemMessage(update.error, MESSAGES, 'Could not save the snippet.')} />
    </FormDialog>
  );
}

function DeleteDialog({ item, onClose }: { item: Snippet; onClose: () => void }) {
  const remove = useDeleteSnippet();
  return (
    <FormDialog
      title={`Delete ${item.name}`}
      hint="Its style no longer applies. This cannot be undone."
      submitLabel="Delete"
      danger
      ready
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate({ id: item.id, version: item.version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <FormError
        message={problemMessage(remove.error, MESSAGES, 'Could not delete the snippet.')}
      />
    </FormDialog>
  );
}

function Row({ item }: { item: Snippet }) {
  const [mode, setMode] = useState<'view' | 'edit' | 'delete'>('view');
  const update = useUpdateSnippet();
  const back = () => {
    setMode('view');
  };

  return (
    <li className="snippet-row record-row">
      <div className="snippet-line record-line">
        <strong className="snippet-title record-title">{item.name}</strong>
        <span className="record-meta mono">{item.id}</span>
        <span className="project-actions record-actions">
          <span className={item.enabled ? 'snippet-state enabled' : 'snippet-state'}>
            {item.enabled ? 'On' : 'Off'}
          </span>
          <IconButton
            icon="edit"
            variant="ghost"
            aria-haspopup="dialog"
            label={`Edit ${item.name}`}
            onClick={() => {
              setMode('edit');
            }}
          />
          <Button
            variant="ghost"
            className="small"
            disabled={update.isPending}
            aria-label={item.enabled ? `Turn off ${item.name}` : `Turn on ${item.name}`}
            onClick={() => {
              update.mutate({ id: item.id, version: item.version, enabled: !item.enabled });
            }}
          >
            {item.enabled ? 'Turn off' : 'Turn on'}
          </Button>
          <IconButton
            icon="remove"
            variant="ghost"
            aria-haspopup="dialog"
            label={`Delete ${item.name}`}
            onClick={() => {
              setMode('delete');
            }}
          />
        </span>
      </div>
      {mode === 'edit' && <EditDialog item={item} onClose={back} />}
      {mode === 'delete' && <DeleteDialog item={item} onClose={back} />}
      <FormError
        message={problemMessage(update.error, MESSAGES, 'Could not change the snippet.')}
      />
    </li>
  );
}

export function SnippetsSection() {
  const snippets = useQuery(snippetsQuery());
  const items = snippets.data ?? [];
  const label = useSectionLabel('CSS snippets');
  const [creating, setCreating] = useState(false);
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <div className="settings-card-head">
        <p className="muted">
          Your own styles on top of the theme. Snippets that are on apply in the order of this list;
          links to other sites and imports are refused.
        </p>
        <IconButton
          icon="add"
          label={SNIPPET_LABEL.create}
          variant="primary"
          aria-haspopup="dialog"
          onClick={() => {
            setCreating(true);
          }}
        />
      </div>
      {snippets.isPending && (
        <SkeletonGroup label="snippets" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {snippets.isError && (
        <Alert
          tone="danger"
          title="Could not load the snippets."
          onRetry={() => {
            void snippets.refetch();
          }}
        />
      )}
      {snippets.data && items.length === 0 && (
        <EmptyState
          title="No snippets yet."
          hint="A snippet adds your own style rules to the interface."
        />
      )}
      {items.length > 0 && (
        <ul className="snippet-list record-list" aria-label="Snippets">
          {items.map((item) => (
            <Row key={item.id} item={item} />
          ))}
        </ul>
      )}
      {creating && (
        <CreateDialog
          taken={items.map((item) => item.id)}
          onClose={() => {
            setCreating(false);
          }}
        />
      )}
    </Panel>
  );
}
