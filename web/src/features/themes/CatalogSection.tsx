import { useQuery } from '@tanstack/react-query';
import { Badge } from '../../shared/ui/Badge';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { THEME_LABEL } from './labels';
import { useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import {
  catalogSourcesQuery,
  catalogThemesQuery,
  useAddCatalogSource,
  useInstallFromCatalog,
  useRemoveCatalogSource,
  type CatalogSource,
  type CatalogSourceStatus,
  type CatalogTheme,
} from '../../shared/query/themeCatalog';
import { FormError } from '../../shared/ui/FormError';
import { AddIcon, RemoveIcon } from '../../shared/ui/icons';
import { FormDialog } from '../settings/FormDialog';
import { ThemeConfirmDialog, confirmationOf } from './ThemeConfirmDialog';
import './themes.css';

const ADD_MESSAGES = {
  'catalog-source-exists': 'This address is already a source.',
  'catalog-source-limit': 'There are too many sources. Remove one first.',
};

const REMOVE_MESSAGES = {
  'version-conflict': 'The sources changed in the meantime. The list is up to date now.',
  'catalog-source-not-found': 'This source is already gone.',
};

const INSTALL_MESSAGES = {
  'catalog-checksum-mismatch': 'The download does not match the catalog and was not installed.',
  'catalog-theme-incompatible': 'This theme does not fit this version of NULLRADIX.',
  'catalog-theme-installed-elsewhere':
    'This theme is installed from another source or by upload. Replace it to continue.',
  'catalog-theme-not-found': 'The source does not offer this theme any more.',
  'catalog-timeout': 'The source did not answer in time.',
  'catalog-unreachable': 'The source cannot be reached.',
  'catalog-http-error': 'The source answered with an error.',
  'catalog-too-large': 'The download is larger than allowed.',
  'catalog-address-refused': 'The download address is not allowed.',
  'catalog-signature-missing': 'A file of the source has no signature. Nothing was installed.',
  'catalog-signature-invalid': 'A file of the source has a wrong signature. Nothing was installed.',
};

// The message the server gave for one field of the add form.
function fieldMessage(error: unknown, field: string): string | null {
  if (!(error instanceof ApiProblemError)) return null;
  return error.fields.find((issue) => issue.field === field)?.message ?? null;
}

function stateText(theme: CatalogTheme): string {
  if (theme.state === 'installed') return `Installed v${theme.installedVersion ?? ''}`;
  if (theme.state === 'update') return `Update from v${theme.installedVersion ?? ''}`;
  if (theme.state === 'other-source') {
    return `Installed v${theme.installedVersion ?? ''} from another source`;
  }
  return 'Not installed';
}

// The proxy path from the daemon is shown and never the address of a source.
const PREVIEW_PATH =
  /^\/api\/v1\/theme-catalog\/sources\/[0-9a-f]{12}\/themes\/[a-z0-9-]+\/preview(\?v=[0-9a-f]+)?$/;

function previewSource(url: string | null | undefined): string | null {
  return typeof url === 'string' && PREVIEW_PATH.test(url) ? url : null;
}

// A plain box with the first letter stands in for a missing or failed image.
function Preview({ theme }: { theme: CatalogTheme }) {
  const src = previewSource(theme.previewUrl);
  const [failed, setFailed] = useState(false);
  if (src === null || failed) {
    return (
      <div className="theme-preview theme-preview-empty" aria-hidden="true">
        {theme.name.slice(0, 1)}
      </div>
    );
  }
  return (
    <img
      className="theme-preview"
      src={src}
      alt={`Preview of ${theme.name}`}
      loading="lazy"
      decoding="async"
      onError={() => {
        setFailed(true);
      }}
    />
  );
}

function ThemeRow({ theme, loadedAt }: { theme: CatalogTheme; loadedAt: number }) {
  const install = useInstallFromCatalog();
  const [confirming, setConfirming] = useState(false);
  const facts = confirmationOf(install.error);
  const asked = install.variables;
  const elsewhere = theme.state === 'other-source';
  const label = theme.state === 'update' ? 'Update' : elsewhere ? 'Replace' : 'Install';
  return (
    <li className="theme-row">
      <Preview key={`${theme.previewUrl ?? ''}@${String(loadedAt)}`} theme={theme} />
      <div className="theme-row-text">
        <strong>{theme.name}</strong>
        <div className="muted">
          v{theme.version} - {stateText(theme)}
          {theme.verified && (
            <>
              {' '}
              <Badge title="The index is signed with the key of its source">Verified</Badge>
            </>
          )}
        </div>
        {theme.description && <div className="muted">{theme.description}</div>}
        {!theme.compatible && <div className="muted">Needs SDK {theme.sdkVersion}.</div>}
      </div>
      {theme.compatible && theme.state !== 'installed' && (
        <button
          type="button"
          className="btn"
          disabled={install.isPending}
          aria-haspopup={elsewhere ? 'dialog' : undefined}
          aria-label={`${label} ${theme.name}`}
          onClick={() => {
            if (elsewhere) setConfirming(true);
            else install.mutate({ sourceId: theme.sourceId, id: theme.id });
          }}
        >
          {install.isPending ? 'Working...' : label}
        </button>
      )}
      {confirming && elsewhere && (
        <FormDialog
          title={`Replace ${theme.name}`}
          hint={
            <>
              <strong>{theme.name}</strong> is installed from another source or by upload. Replace
              it with this one?
            </>
          }
          submitLabel="Replace"
          danger
          plain
          ready
          pending={install.isPending}
          onSubmit={() => {
            install.mutate(
              { sourceId: theme.sourceId, id: theme.id, replace: true },
              {
                onSettled: () => {
                  setConfirming(false);
                },
              },
            );
          }}
          onClose={() => {
            setConfirming(false);
          }}
        />
      )}
      <FormError
        message={
          facts
            ? null
            : problemMessage(install.error, INSTALL_MESSAGES, 'Could not install the theme.')
        }
      />
      {facts && asked && (
        <ThemeConfirmDialog
          facts={facts}
          busy={install.isPending}
          onConfirm={() => {
            install.mutate({
              ...asked,
              ...(facts.sha256 ? { confirmedSha256: facts.sha256 } : {}),
            });
          }}
          onCancel={install.reset}
        />
      )}
    </li>
  );
}

function Problems({ sources }: { sources: CatalogSourceStatus[] }) {
  return (
    <>
      {sources.map((status) => (
        <div key={status.source.id}>
          {status.problem && (
            <FormError message={`${status.source.url}: ${status.problem.message}.`} />
          )}
          {status.skipped.length > 0 && (
            <details className="catalog-skipped muted">
              <summary>
                {status.skipped.length} entries of {status.source.url} were skipped
              </summary>
              <ul>
                {status.skipped.map((skipped) => (
                  <li key={skipped.index}>
                    #{skipped.index}
                    {skipped.id && ` (${skipped.id})`}: {skipped.reason}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      ))}
    </>
  );
}

function AddSourceDialog({ onClose }: { onClose: () => void }) {
  const add = useAddCatalogSource();
  const [url, setUrl] = useState('');
  const [publicKey, setPublicKey] = useState('');
  const keyProblem = fieldMessage(add.error, 'publicKey');
  return (
    <FormDialog
      title={THEME_LABEL.addSource}
      hint="The https address of an index file that lists themes. With a key, every file of the source must be signed with it."
      submitLabel="Add source"
      plain
      ready={url.trim() !== ''}
      pending={add.isPending}
      dirty={url !== '' || publicKey !== ''}
      onSubmit={() => {
        add.mutate({ url, publicKey: publicKey.trim() }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{THEME_LABEL.sourceAddress}</span>
        <input
          type="url"
          value={url}
          placeholder="https://example.com/themes.json"
          onChange={(event) => {
            setUrl(event.target.value);
          }}
        />
      </label>
      <label className="field">
        <span>{THEME_LABEL.publicKey}</span>
        <input
          type="text"
          value={publicKey}
          placeholder="RWQ..."
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => {
            setPublicKey(event.target.value);
          }}
        />
      </label>
      <FormError
        message={keyProblem ?? problemMessage(add.error, ADD_MESSAGES, 'Could not add the source.')}
      />
    </FormDialog>
  );
}

function RemoveSourceDialog({
  source,
  version,
  onClose,
}: {
  source: CatalogSource;
  version: number;
  onClose: () => void;
}) {
  const remove = useRemoveCatalogSource();
  return (
    <FormDialog
      title="Remove source"
      hint={
        <>
          <strong>{source.url}</strong> is no longer asked for themes. Installed themes stay.
        </>
      }
      submitLabel="Remove"
      danger
      plain
      ready
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate({ id: source.id, version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <FormError
        message={problemMessage(remove.error, REMOVE_MESSAGES, 'Could not remove the source.')}
      />
    </FormDialog>
  );
}

export function CatalogSection() {
  const sources = useQuery(catalogSourcesQuery());
  const items = sources.data?.items ?? [];
  const themes = useQuery(catalogThemesQuery(items.length > 0));
  const [adding, setAdding] = useState(false);
  const [removing, setRemoving] = useState<CatalogSource | null>(null);
  const liveSources = new Set(items.map((source) => source.id));
  const offeredThemes = (themes.data?.items ?? []).filter((theme) =>
    liveSources.has(theme.sourceId),
  );
  const statuses = (themes.data?.sources ?? []).filter((status) =>
    liveSources.has(status.source.id),
  );

  return (
    <section className="panel page-section settings-card" aria-labelledby="catalog-heading">
      <div className="settings-card-head">
        <h3 id="catalog-heading">{THEME_LABEL.catalog}</h3>
        <button
          type="button"
          className="btn action-icon"
          aria-haspopup="dialog"
          aria-label={THEME_LABEL.addSource}
          title={THEME_LABEL.addSource}
          onClick={() => {
            setAdding(true);
          }}
        >
          <AddIcon />
        </button>
      </div>
      {sources.isPending && (
        <SkeletonGroup label="catalog sources" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {sources.isError && (
        <Alert
          tone="danger"
          title="Could not load the catalog sources."
          onRetry={() => {
            void sources.refetch();
          }}
        />
      )}
      {sources.data && items.length === 0 && (
        <EmptyState
          title="No source yet."
          hint="A source is the https address of an index file that lists themes."
        />
      )}
      <ul className="theme-list" aria-label="Catalog sources">
        {items.map((source) => (
          <li key={source.id} className="theme-row">
            <div className="theme-row-text">{source.url}</div>
            <button
              type="button"
              className="btn action-icon"
              aria-haspopup="dialog"
              aria-label={`Remove source ${source.url}`}
              title={`Remove source ${source.url}`}
              onClick={() => {
                setRemoving(source);
              }}
            >
              <RemoveIcon />
            </button>
          </li>
        ))}
      </ul>
      {removing && items.some((item) => item.id === removing.id) && (
        <RemoveSourceDialog
          source={removing}
          version={sources.data?.version ?? 0}
          onClose={() => {
            setRemoving(null);
          }}
        />
      )}
      {adding && (
        <AddSourceDialog
          onClose={() => {
            setAdding(false);
          }}
        />
      )}
      {items.length > 0 && (
        <>
          <h4>{THEME_LABEL.available}</h4>
          <button
            type="button"
            className="btn"
            disabled={themes.isFetching}
            onClick={() => {
              void themes.refetch();
            }}
          >
            {themes.isFetching ? 'Loading...' : 'Refresh'}
          </button>
          {themes.isError && <FormError message="Could not load the catalog." />}
          {themes.data && (
            <>
              <Problems sources={statuses} />
              {offeredThemes.length === 0 && <p className="muted">No themes offered.</p>}
              <ul className="theme-list" aria-label={THEME_LABEL.available}>
                {offeredThemes.map((theme) => (
                  <ThemeRow
                    key={`${theme.sourceId}/${theme.id}`}
                    theme={theme}
                    loadedAt={themes.dataUpdatedAt}
                  />
                ))}
              </ul>
            </>
          )}
        </>
      )}
    </section>
  );
}
