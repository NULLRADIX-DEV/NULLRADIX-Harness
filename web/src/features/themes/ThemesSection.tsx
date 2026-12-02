import { useQuery } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { THEME_LABEL } from './labels';
import { useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import {
  themesQuery,
  useInstallTheme,
  useRemoveTheme,
  useSetThemeCode,
  type Theme,
} from '../../shared/query/themes';
import { FormError } from '../../shared/ui/FormError';
import { AddIcon, RemoveIcon } from '../../shared/ui/icons';
import { FormDialog } from '../settings/FormDialog';
import { ThemeConfirmDialog, confirmationOf } from './ThemeConfirmDialog';
import './themes.css';

export const PACKAGE_EXTENSION = '.nullradix';

const MESSAGES = {
  'theme-manifest-invalid': 'The manifest of this package is not valid.',
  'theme-package-invalid': 'This is not a valid theme package.',
  'theme-id-reserved': 'The package uses the name of a built-in theme.',
  'version-conflict': 'This theme changed in the meantime. The list is up to date now.',
  'theme-not-found': 'This theme is not installed any more.',
  'theme-has-no-code': 'This theme has no code to run any more.',
};

// Theme code is the one thing here running inside the app; it has its own switch.
function CodeSwitch({ theme }: { theme: Theme }) {
  const set = useSetThemeCode();
  return (
    <div className="theme-code">
      <label className="check">
        <input
          type="checkbox"
          role="switch"
          disabled={set.isPending}
          checked={theme.codeEnabled}
          onChange={(event) => {
            set.mutate({ id: theme.id, enabled: event.target.checked, version: theme.version });
          }}
        />
        <span>Run the code of {theme.name}</span>
      </label>
      <p className="claude-theme-warn">
        Theme code runs in NULLRADIX with full rights. Turn it on only for themes you trust. It
        takes effect after a reload and only while the theme is chosen.
      </p>
      <FormError message={problemMessage(set.error, MESSAGES, 'Could not change the switch.')} />
    </div>
  );
}

function RemoveRow({ theme }: { theme: Theme }) {
  const remove = useRemoveTheme();
  const [asking, setAsking] = useState(false);
  return (
    <li className="theme-row">
      {theme.previewUrl && <img className="theme-preview" src={theme.previewUrl} alt="" />}
      <div className="theme-row-text">
        <strong>{theme.name}</strong>
        <div className="muted">
          {theme.author} - v{theme.packageVersion} - {theme.colorScheme}
        </div>
        {theme.hasCode && <CodeSwitch theme={theme} />}
      </div>
      <button
        type="button"
        className="btn action-icon"
        aria-haspopup="dialog"
        aria-label={`Remove ${theme.name}`}
        title={`Remove ${theme.name}`}
        onClick={() => {
          setAsking(true);
        }}
      >
        <RemoveIcon />
      </button>
      {asking && (
        <FormDialog
          title={`Remove ${theme.name}`}
          hint="The installed package is deleted. This cannot be undone."
          submitLabel="Remove"
          danger
          plain
          ready
          pending={remove.isPending}
          onSubmit={() => {
            remove.mutate({ id: theme.id, version: theme.version });
          }}
          onClose={() => {
            setAsking(false);
          }}
        >
          <FormError
            message={problemMessage(remove.error, MESSAGES, 'Could not remove the theme.')}
          />
        </FormDialog>
      )}
    </li>
  );
}

// Installs a package file; plain like the section and out of reach of theme code.
function InstallDialog({ onClose }: { onClose: () => void }) {
  const install = useInstallTheme();
  const [file, setFile] = useState<File | null>(null);
  const facts = confirmationOf(install.error);
  const asked = install.variables;
  return (
    <FormDialog
      title={THEME_LABEL.installPackage}
      hint={`A ${PACKAGE_EXTENSION} file. The command nullradix theme install FILE does the same.`}
      submitLabel="Install"
      plain
      ready={file !== null}
      pending={install.isPending}
      dirty={file !== null}
      onSubmit={() => {
        if (file) install.mutate({ file }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{THEME_LABEL.packageFile}</span>
        <input
          type="file"
          accept={PACKAGE_EXTENSION}
          disabled={install.isPending}
          onChange={(event) => {
            install.reset();
            setFile(event.target.files?.[0] ?? null);
          }}
        />
      </label>
      <FormError
        message={
          facts ? null : problemMessage(install.error, MESSAGES, 'Could not install the package.')
        }
      />
      {facts && asked && (
        <ThemeConfirmDialog
          facts={facts}
          busy={install.isPending}
          onConfirm={() => {
            install.mutate({ file: asked.file, confirmed: true }, { onSuccess: onClose });
          }}
          onCancel={install.reset}
        />
      )}
    </FormDialog>
  );
}

// Plain elements, never slots: the code switch must not depend on theme code.
export function ThemesSection() {
  const themes = useQuery(themesQuery());
  const [installing, setInstalling] = useState(false);
  const items = themes.data?.items ?? [];

  return (
    <section className="panel page-section settings-card" aria-labelledby="themes-heading">
      <div className="settings-card-head">
        <h3 id="themes-heading">{THEME_LABEL.installed}</h3>
        <button
          type="button"
          className="btn action-icon"
          aria-haspopup="dialog"
          aria-label={THEME_LABEL.installPackage}
          title={THEME_LABEL.installPackage}
          onClick={() => {
            setInstalling(true);
          }}
        >
          <AddIcon />
        </button>
      </div>
      {themes.isPending && (
        <SkeletonGroup label="themes" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {themes.isError && (
        <Alert
          tone="danger"
          title="Could not load the themes."
          onRetry={() => {
            void themes.refetch();
          }}
        />
      )}
      {themes.data && items.length === 0 && (
        <EmptyState
          title="No theme package is installed."
          hint={`Install one from a ${PACKAGE_EXTENSION} file or with \`nullradix theme install FILE\`.`}
        />
      )}
      <ul className="theme-list" aria-label={THEME_LABEL.installed}>
        {items.map((theme) => (
          <RemoveRow key={theme.id} theme={theme} />
        ))}
      </ul>
      {installing && (
        <InstallDialog
          onClose={() => {
            setInstalling(false);
          }}
        />
      )}
    </section>
  );
}
