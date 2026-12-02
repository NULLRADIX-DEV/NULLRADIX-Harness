import { useQuery } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { CUSTOMIZATION_LABEL } from './labels';
import { useSectionLabel } from '../settings/sectionContext';
import { useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { FormError } from '../../shared/ui/FormError';
import {
  customizationsQuery,
  useCreateCustomization,
  useDeleteCustomization,
  useUpdateCustomization,
  type Customization,
  type ExtensionPoint,
} from './queries';
import './customizations.css';
import { Input } from '../../shared/ui/Input';
import { Select } from '../../shared/ui/Select';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { Panel } from '../../shared/ui/Panel';
import { FormDialog } from '../settings/FormDialog';
import { useOpenedItem } from '../settings/openedItem';

export const POINT_LABELS: Readonly<Record<ExtensionPoint, string>> = {
  skill: 'Skill',
  'output-style': 'Output style',
};

const STATE_LABELS = {
  active: 'Active',
  fallback: 'Shipped file in charge',
  disabled: 'Disabled',
} as const;

const MESSAGES = {
  'version-conflict': 'This customization changed in the meantime. The list is up to date now.',
  'customization-not-found': 'This customization no longer exists.',
  'customization-exists': 'This name is already customized.',
  'customization-name-invalid':
    'Use lowercase letters, digits and single hyphens, at most 64 characters.',
  'customization-content-empty': 'The text is empty.',
  'customization-no-standard': 'Nothing is shipped under this name, so there is nothing to copy.',
};

function CreateDialog({ onClose }: { onClose: () => void }) {
  const [point, setPoint] = useState<ExtensionPoint>('skill');
  const [name, setName] = useState('');
  const [content, setContent] = useState('');
  const create = useCreateCustomization();

  return (
    <FormDialog
      title={CUSTOMIZATION_LABEL.create}
      submitLabel="Add customization"
      wide
      ready={name !== ''}
      pending={create.isPending}
      dirty={name !== '' || content !== ''}
      onSubmit={() => {
        create.mutate(
          { point, name, ...(content.trim() !== '' && { content }) },
          { onSuccess: onClose },
        );
      }}
      onClose={onClose}
    >
      <div className="form-row">
        <label className="field">
          <span>{CUSTOMIZATION_LABEL.kind}</span>
          <Select
            value={point}
            options={[
              { value: 'skill', label: POINT_LABELS.skill },
              { value: 'output-style', label: POINT_LABELS['output-style'] },
            ]}
            onChange={(next) => {
              setPoint(next === 'output-style' ? 'output-style' : 'skill');
            }}
          />
        </label>
        <label className="field customization-name-field">
          <span>{CUSTOMIZATION_LABEL.name}</span>
          <input
            className="mono"
            value={name}
            maxLength={64}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => {
              setName(event.target.value);
            }}
          />
        </label>
      </div>
      <label className="field">
        <span>{CUSTOMIZATION_LABEL.text}</span>
        <Input
          multiline
          className="customization-content"
          value={content}
          placeholder="The whole file with its head. Left empty copies the shipped file."
          onChange={(text) => {
            setContent(text);
          }}
        />
      </label>
      <FormError
        message={problemMessage(create.error, MESSAGES, 'Could not add the customization.')}
      />
    </FormDialog>
  );
}

function EditDialog({ item: latest, onClose }: { item: Customization; onClose: () => void }) {
  const [item, refused] = useOpenedItem(latest);
  const [content, setContent] = useState(item.content);
  const update = useUpdateCustomization();

  return (
    <FormDialog
      title={`Edit ${item.name}`}
      submitLabel="Save"
      wide
      ready={content !== item.content}
      pending={update.isPending}
      dirty={content !== item.content}
      onSubmit={() => {
        update.mutate(
          { point: item.point, name: item.name, version: item.version, content },
          { onSuccess: onClose, onError: refused },
        );
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{CUSTOMIZATION_LABEL.text}</span>
        <Input
          multiline
          className="customization-content"
          value={content}
          onChange={(text) => {
            setContent(text);
          }}
        />
      </label>
      <FormError message={problemMessage(update.error, MESSAGES, 'Could not save the text.')} />
    </FormDialog>
  );
}

function ResetDialog({ item, onClose }: { item: Customization; onClose: () => void }) {
  const remove = useDeleteCustomization();
  return (
    <FormDialog
      title={`Reset ${item.name}`}
      hint={
        <>
          Drop <strong>{item.name}</strong>? The shipped file, if any, is in charge again.
        </>
      }
      submitLabel="Drop"
      danger
      ready
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate(
          { point: item.point, name: item.name, version: item.version },
          { onSuccess: onClose },
        );
      }}
      onClose={onClose}
    >
      <FormError
        message={problemMessage(remove.error, MESSAGES, 'Could not drop the customization.')}
      />
    </FormDialog>
  );
}

function Row({ item }: { item: Customization }) {
  const [mode, setMode] = useState<'view' | 'edit' | 'delete'>('view');
  const update = useUpdateCustomization();
  const back = () => {
    setMode('view');
  };

  return (
    <li className="customization-row">
      <div className="customization-line">
        <div className="customization-title">
          <strong className="mono">{item.name}</strong>{' '}
          <span className="muted">
            {POINT_LABELS[item.point]} -{' '}
            {item.kind === 'replace' ? 'replaces the shipped one' : 'new'}
            {' - '}
            {STATE_LABELS[item.state]}
          </span>
        </div>
        <span className="project-actions">
          <IconButton
            icon="edit"
            aria-haspopup="dialog"
            label={`Edit ${item.name}`}
            onClick={() => {
              setMode('edit');
            }}
          />
          <Button
            disabled={update.isPending}
            aria-label={item.enabled ? `Disable ${item.name}` : `Enable ${item.name}`}
            onClick={() => {
              update.mutate({
                point: item.point,
                name: item.name,
                version: item.version,
                enabled: !item.enabled,
              });
            }}
          >
            {item.enabled ? 'Disable' : 'Enable'}
          </Button>
          <Button
            aria-haspopup="dialog"
            aria-label={`Reset ${item.name}`}
            onClick={() => {
              setMode('delete');
            }}
          >
            Reset
          </Button>
        </span>
      </div>
      {item.problems.map((problem) => (
        <p key={`${problem.code}:${problem.message}`} className="form-error">
          {problem.message}
        </p>
      ))}
      {item.warnings.map((warning) => (
        <p key={`${warning.code}:${warning.message}`} className="muted">
          {warning.message}
        </p>
      ))}
      {mode === 'edit' && <EditDialog item={item} onClose={back} />}
      {mode === 'delete' && <ResetDialog item={item} onClose={back} />}
      <FormError
        message={problemMessage(update.error, MESSAGES, 'Could not change the customization.')}
      />
    </li>
  );
}

export function CustomizationsSection() {
  const customizations = useQuery(customizationsQuery());
  const items = customizations.data ?? [];
  const label = useSectionLabel('Customizations');
  const [creating, setCreating] = useState(false);
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <div className="settings-card-head">
        <p className="muted">
          Your own skills and output styles. They replace a shipped one of the same name or come on
          top; a text with problems leaves the shipped file in charge.
        </p>
        <IconButton
          icon="add"
          label={CUSTOMIZATION_LABEL.create}
          variant="primary"
          aria-haspopup="dialog"
          onClick={() => {
            setCreating(true);
          }}
        />
      </div>
      {customizations.isPending && (
        <SkeletonGroup label="customizations" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {customizations.isError && (
        <Alert
          tone="danger"
          title="Could not load the customizations."
          onRetry={() => {
            void customizations.refetch();
          }}
        />
      )}
      {customizations.data && items.length === 0 && (
        <EmptyState
          title="Nothing is customized yet."
          hint="Customized files of the interface show up here."
        />
      )}
      <ul className="customization-list" aria-label="Customizations">
        {items.map((item) => (
          <Row key={`${item.point}/${item.name}`} item={item} />
        ))}
      </ul>
      {creating && (
        <CreateDialog
          onClose={() => {
            setCreating(false);
          }}
        />
      )}
    </Panel>
  );
}
