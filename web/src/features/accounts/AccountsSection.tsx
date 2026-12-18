import { useQuery } from '@tanstack/react-query';
import { Badge } from '../../shared/ui/Badge';
import { Alert } from '../../shared/ui/Alert';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { ACCOUNT_LABEL, KIND_LABEL, LOGIN_WITH } from './labels';
import { initials, reachedLimit, resetTime } from './usageRing';
import { useSection, useSectionLabel } from '../settings/sectionContext';
import { useUnsavedChanges } from '../settings/unsaved';
import { useId, useState, type CSSProperties, type SubmitEvent } from 'react';
import { createPortal } from 'react-dom';
import {
  CLAUDE_NOT_FOUND_MESSAGE,
  CODEX_NOT_FOUND_MESSAGE,
  problemMessage,
} from '../../shared/api/problemMessage';
import { problemFix } from '../../shared/api/problemFixes';
import { FormError } from '../../shared/ui/FormError';
import {
  accountsQuery,
  secretsStatusQuery,
  usageQuery,
  useClearRunToken,
  useResetSecrets,
  useResumeAccount,
  useCreateAccount,
  useDeleteAccount,
  useSendLoginCode,
  useSetRunToken,
  useStartLogin,
  useCancelLogin,
  useCreateAccountLogin,
  useUpdateAccount,
  type Account,
  type AccountKind,
  type AccountStatus,
  type LoginStatus,
  type SecretsHealth,
} from './queries';
import './accounts.css';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { Panel } from '../../shared/ui/Panel';
import { Select } from '../../shared/ui/Select';
import { FormDialog } from '../settings/FormDialog';
import { useOpenedItem } from '../settings/openedItem';
import { STEP_UP_HOW, StepUpPanel } from '../stepUp/StepUpPanel';
import { askedForConfirmation, useConfirmation } from '../stepUp/useConfirmation';

export const NAME_MAX_LENGTH = 60;
export const CONFLICT_MESSAGE = 'This account changed in the meantime. The list is up to date now.';
export const GONE_MESSAGE = 'This account no longer exists.';
export const CODEX_LOGIN_BUSY_MESSAGE =
  'Another Codex login is running. Finish or cancel it first, then try again.';
export const LIMIT_MESSAGE = 'Enter a whole number from 1 to 100, or leave the field empty.';

const MESSAGES = {
  'version-conflict': CONFLICT_MESSAGE,
  'account-not-found': GONE_MESSAGE,
  'run-token-invalid':
    'This does not look like a token of `claude setup-token`. It starts with sk-ant-oat.',
  'secret-store-failed': 'The system secret store did not answer. Try again in a moment.',
  'secret-vault-changed': 'The secrets were reset in the meantime. Enter the token again.',
  'command-change-needs-person': 'Only the person in the app can change a run token.',
  'claude-not-found': CLAUDE_NOT_FOUND_MESSAGE,
  'codex-not-found': CODEX_NOT_FOUND_MESSAGE,
  'codex-login-busy': CODEX_LOGIN_BUSY_MESSAGE,
};

const REMOVE_MESSAGES = {
  ...MESSAGES,
  'command-change-needs-person': 'Only the person in the app can remove an account.',
};

const CLEAR_MESSAGES = {
  ...MESSAGES,
  'step-up-required': `Removing the run token needs a confirmation. ${STEP_UP_HOW}`,
};

const RESET_MESSAGES = {
  'command-change-needs-person': 'Only the person in the app can reset the secrets.',
  'secret-reset-conflict': 'An account changed in the meantime. Try again.',
  'secret-store-failed': 'The system secret store did not answer. Try again in a moment.',
};

export const LOCKED_CAUSE = {
  'key-missing': 'The data key that opens the stored tokens is not on this machine.',
  'key-wrong': 'The data key on this machine does not open the stored tokens of this database.',
  'vault-missing': 'The database holds stored tokens but no record of the vault that sealed them.',
} as const;

export const LOCKED_REMEDY =
  'Reset the secrets, then enter the run tokens again. Backups never hold the data key.';

export const STORE_UNREACHABLE =
  'The system secret store did not answer, so the stored tokens cannot be read or changed now. Unlock it or start its service; nothing needs to be reset.';

export const DATABASE_FAILED =
  'The database did not answer, so the stored tokens cannot be checked now. Try again in a moment; nothing needs to be reset.';

export const REASONS = {
  off: 'Claude usage is switched off, so no limits are read.',
  disabled: 'No limits are read while the account is disabled.',
  'no-login': 'Log in with Claude to see usage.',
  'token-expired': 'The login expired. Log in again with Claude Code.',
  'request-failed': 'Anthropic did not answer. Trying again soon.',
  'rate-limited': 'Anthropic asked to wait. Trying again later.',
  'no-data': 'No data yet. Codex records the limits after a run.',
} as const;

// Codex has no Claude usage switch behind these.
const CODEX_REASONS: Partial<Record<keyof typeof REASONS, string>> = {
  off: 'Usage is switched off, so no limits are read.',
  'no-login': 'Log in with ChatGPT to see usage.',
};

function reasonText(kind: AccountKind, reason: keyof typeof REASONS): string {
  return (kind === 'codex' ? CODEX_REASONS[reason] : undefined) ?? REASONS[reason];
}

function UsageRing({
  account,
  usage,
}: {
  account: Account;
  usage: AccountStatus['usage'] | undefined;
}) {
  const letters = initials(account.name);
  const windows = [
    { percent: usage?.fiveHour?.percent ?? 0, limit: account.limitFiveHour },
    { percent: usage?.sevenDay?.percent ?? 0, limit: account.limitWeek },
  ];

  return (
    <span className="account-ring" aria-hidden="true">
      {windows.map(({ percent, limit }, index) => (
        <span
          key={index}
          className={reachedLimit(percent, limit) ? 'over' : undefined}
          style={
            { '--ring-fill': `${String(Math.max(0, Math.min(percent, 100)))}%` } as CSSProperties
          }
        />
      ))}
      <strong>{letters || '?'}</strong>
    </span>
  );
}

function Meter({
  label,
  window,
  limit,
}: {
  label: string;
  window: { percent: number; resetsAt?: number | null } | null | undefined;
  limit: number | null | undefined;
}) {
  const reset = resetTime(window?.resetsAt);
  const over = window && reachedLimit(window.percent, limit);
  return (
    <span className={`account-meter${over ? ' over' : ''}`}>
      <span>{label}</span>
      {window && (
        <meter
          className="visually-hidden"
          min={0}
          max={100}
          value={Math.min(window.percent, 100)}
          aria-label={`${label} usage`}
        />
      )}
      <strong>{window ? `${String(window.percent)}%` : '-'}</strong>
      {reset !== null && <span className="account-reset muted">resets {reset}</span>}
    </span>
  );
}

// What Claude Code printed on a failed login, without the page, the prompt and the progress lines.
export function failureText(output: string): string {
  return output
    .split(/\r?\n/)
    .map((line) => line.replace(/^.*Paste code here if prompted >\s*/, ''))
    .filter(
      (line) =>
        line.trim() !== '' && !/https?:\/\//.test(line) && !line.startsWith('Opening browser'),
    )
    .slice(-6)
    .join('\n');
}

function LoginBox({
  account,
  login,
  loggedIn,
}: {
  account: Account;
  login: LoginStatus | null | undefined;
  // null while the Claude usage is off: the login was not looked at
  loggedIn: boolean | null;
}) {
  const [code, setCode] = useState('');
  const [device, setDevice] = useState(false);
  useUnsavedChanges(code !== '');
  const start = useStartLogin();
  const send = useSendLoginCode();
  const cancel = useCancelLogin();
  const codex = account.kind === 'codex';
  const provider = LOGIN_WITH[account.kind];
  const begin = () => {
    start.mutate({ id: account.id, ...(codex && device ? { device } : {}) });
  };
  const deviceSwitch = codex && (
    <label className="check">
      <input
        type="checkbox"
        aria-label={`Log in ${account.name} with a device code`}
        checked={device}
        disabled={!account.enabled}
        onChange={(event) => {
          setDevice(event.target.checked);
        }}
      />
      <span>{ACCOUNT_LABEL.deviceLogin}</span>
    </label>
  );
  if (!login || login.state === 'done' || login.state === 'cancelled') {
    return (
      <div className="account-login account-login-action">
        <Button
          type="button"
          variant={loggedIn === false ? 'primary' : 'secondary'}
          disabled={start.isPending || !account.enabled}
          aria-label={`Log in ${account.name} with ${provider}`}
          onClick={begin}
        >
          {loggedIn === true ? 'Log in again' : `Log in with ${provider}`}
        </Button>
        {deviceSwitch}
        <FormError
          message={problemMessage(start.error, MESSAGES, 'Could not start the login.')}
          fix={problemFix(start.error)}
        />
      </div>
    );
  }

  if (login.state === 'failed') {
    const reason = failureText(login.output);
    return (
      <div className="account-login" role="group" aria-label={`Login of ${account.name}`}>
        <p className="form-error">The login failed.</p>
        {reason !== '' && <pre className="account-login-output">{reason}</pre>}
        <Button type="button" disabled={start.isPending} onClick={begin}>
          Try again
        </Button>
        {deviceSwitch}
        <FormError
          message={problemMessage(start.error, MESSAGES, 'Could not start the login.')}
          fix={problemFix(start.error)}
        />
      </div>
    );
  }

  // a Codex login ends by itself in the browser; there is no code to hand over
  if (codex) {
    return (
      <div className="account-login" role="group" aria-label={`Login of ${account.name}`}>
        {login.deviceCode ? (
          <>
            <p>Open the login page and enter this code:</p>
            <p>
              <code className="account-device-code">{login.deviceCode}</code>
            </p>
          </>
        ) : (
          <p>Log in with this account in the browser. The login ends by itself.</p>
        )}
        {login.url ? (
          <p className="field-hint muted">
            {login.deviceCode ? '' : 'No window opened? '}
            <a href={login.url} target="_blank" rel="noreferrer">
              Open the login page
            </a>
          </p>
        ) : (
          <p className="field-hint muted">Waiting for the login page...</p>
        )}
        <div className="form-row">
          <Button
            type="button"
            disabled={cancel.isPending}
            onClick={() => {
              cancel.mutate(account.id);
            }}
          >
            Cancel login
          </Button>
        </div>
      </div>
    );
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    send.mutate(
      { id: account.id, code: code.trim() },
      {
        onSuccess: () => {
          setCode('');
        },
      },
    );
  }

  return (
    <form
      className="account-login"
      role="group"
      aria-label={`Login of ${account.name}`}
      onSubmit={submit}
    >
      <p>
        Log in with this account in the browser. Claude then shows a code: paste it here and send
        it.
      </p>
      {login.url && (
        <p className="field-hint muted">
          No window opened?{' '}
          <a href={login.url} target="_blank" rel="noreferrer">
            Open the login page
          </a>
        </p>
      )}
      <div className="form-row">
        <label className="field account-token-field">
          <span className="visually-hidden">Code from the browser</span>
          <input
            value={code}
            autoComplete="off"
            spellCheck={false}
            placeholder="Code from the browser"
            aria-label="Code from the browser"
            onChange={(event) => {
              setCode(event.target.value);
            }}
          />
        </label>
        <Button type="submit" disabled={send.isPending || code.trim() === ''}>
          Send code
        </Button>
        <Button
          type="button"
          disabled={cancel.isPending}
          onClick={() => {
            cancel.mutate(account.id);
          }}
        >
          Cancel login
        </Button>
      </div>
      <FormError message={problemMessage(send.error, MESSAGES, 'Could not send the code.')} />
    </form>
  );
}

function loginTone(status: AccountStatus): string {
  if (status.login?.state === 'running') return 'waiting';
  if (typeof status.loggedIn !== 'boolean') return 'unchecked';
  return status.loggedIn ? 'connected' : 'disconnected';
}

// A login nobody looked at is no missing login: the usage switch keeps the files unread.
function loginText(status: AccountStatus, kind: AccountKind): string {
  if (status.login?.state === 'running') return 'login in progress';
  if (typeof status.loggedIn !== 'boolean') {
    return `login not checked while ${kind === 'codex' ? '' : 'Claude '}usage is off`;
  }
  return status.loggedIn ? 'logged in' : 'not logged in';
}

// Login, plan and limits of an account; without numbers the reason says why.
function UsageLine({ account, status }: { account: Account; status: AccountStatus | undefined }) {
  if (!status) return <p className="account-usage-note muted">Usage unavailable</p>;
  const { usage } = status;
  const reason = usage.reason ? reasonText(account.kind, usage.reason) : null;
  return (
    <div className="account-usage" aria-label={`Usage of ${account.name}`}>
      <div className="account-status">
        {status.email && <span className="account-email muted">{status.email}</span>}
        {usage.plan && <Badge>{usage.plan}</Badge>}
        {account.enabled && (
          <span className={`account-login-state ${loginTone(status)}`}>
            {loginText(status, account.kind)}
          </span>
        )}
      </div>
      {reason === null && account.enabled ? (
        <div className="account-windows">
          <Meter label="5 hours" window={usage.fiveHour} limit={account.limitFiveHour} />
          <Meter label="Week" window={usage.sevenDay} limit={account.limitWeek} />
        </div>
      ) : (
        <p className="account-usage-note muted">{reason ?? REASONS.disabled}</p>
      )}
    </div>
  );
}

// The providers a person adds accounts for; OpenRouter accounts have no login to run.
const ADDABLE_KINDS = [
  { value: 'claude', label: 'Claude' },
  { value: 'codex', label: 'ChatGPT (Codex)' },
] as const;

function AddAccountDialog({ onClose }: { onClose: () => void }) {
  const [kind, setKind] = useState<(typeof ADDABLE_KINDS)[number]['value']>('claude');
  const [name, setName] = useState('');
  const [email, setEmail] = useState('');
  const [dir, setDir] = useState('');
  const [device, setDevice] = useState(false);
  const create = useCreateAccount();
  const createWithLogin = useCreateAccountLogin();
  const busy = create.isPending || createWithLogin.isPending;
  const codex = kind === 'codex';
  const provider = LOGIN_WITH[kind];

  // a typed folder is taken over as it is; a login would make a new one
  const adopting = dir.trim() !== '';

  function addAndLogIn() {
    createWithLogin.mutate(
      {
        ...(codex ? { kind } : {}),
        ...(name.trim() === '' ? {} : { name }),
        ...(!codex && email.trim() !== '' ? { email: email.trim() } : {}),
        ...(codex && device ? { device } : {}),
      },
      { onSuccess: onClose },
    );
  }

  function add() {
    create.mutate(
      { name, ...(codex ? { kind } : {}), ...(adopting ? { configDir: dir.trim() } : {}) },
      { onSuccess: onClose },
    );
  }

  const plainAdd = { label: ACCOUNT_LABEL.add, ready: name.trim() !== '', onClick: add };
  return (
    <FormDialog
      title="New account"
      hint={
        codex
          ? 'Without a name, the account is named after the email once it is logged in.'
          : 'The email is optional and fills the login page. Without a name, the account is named after the email once it is logged in.'
      }
      submitLabel={adopting ? ACCOUNT_LABEL.add : `Add and log in with ${provider}`}
      ready={adopting ? name.trim() !== '' : true}
      pending={busy}
      dirty={name !== '' || email !== '' || dir !== '' || kind !== 'claude' || device}
      onSubmit={adopting ? add : addAndLogIn}
      onClose={onClose}
      {...(adopting ? {} : { secondary: plainAdd })}
    >
      <label className="field">
        <span>{ACCOUNT_LABEL.kind}</span>
        <Select
          value={kind}
          options={ADDABLE_KINDS}
          aria-label={ACCOUNT_LABEL.kind}
          onChange={(value) => {
            setKind(value === 'codex' ? 'codex' : 'claude');
          }}
        />
      </label>
      <label className="field">
        <span>{ACCOUNT_LABEL.name}</span>
        <input
          value={name}
          maxLength={NAME_MAX_LENGTH}
          autoComplete="off"
          onChange={(event) => {
            setName(event.target.value);
          }}
        />
      </label>
      {codex ? (
        <label className="check">
          <input
            type="checkbox"
            checked={device}
            onChange={(event) => {
              setDevice(event.target.checked);
            }}
          />
          <span>{ACCOUNT_LABEL.deviceLogin}</span>
        </label>
      ) : (
        <label className="field">
          <span>{ACCOUNT_LABEL.email}</span>
          <input
            type="email"
            value={email}
            placeholder="me@example.com"
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => {
              setEmail(event.target.value);
            }}
          />
        </label>
      )}
      <details className="account-more">
        <summary>
          {codex ? ACCOUNT_LABEL.existingCodexFolder : ACCOUNT_LABEL.existingFolder}
        </summary>
        <label className="field">
          <span>{ACCOUNT_LABEL.folder}</span>
          <input
            className="mono"
            value={dir}
            placeholder={codex ? '~/.codex' : '~/.mcacc/work/claude'}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => {
              setDir(event.target.value);
            }}
          />
        </label>
        <p className="field-hint muted">
          {codex
            ? 'For a folder where Codex is already logged in; the account takes it over without a new login.'
            : 'For a folder where Claude Code is already logged in; the account takes it over without a new login.'}{' '}
          Without one, the account gets its own folder.
        </p>
      </details>
      <FormError message={problemMessage(create.error, MESSAGES, 'Could not add the account.')} />
      <FormError
        message={problemMessage(createWithLogin.error, MESSAGES, 'Could not add the account.')}
        fix={problemFix(createWithLogin.error)}
      />
    </FormDialog>
  );
}

function limitText(value: number | null | undefined): string {
  return value === null || value === undefined ? '' : String(value);
}

// A whole number from 1 to 100, null for an empty field, undefined for anything else.
function parseLimit(text: string): number | null | undefined {
  const trimmed = text.trim();
  if (trimmed === '') return null;
  const limit = Number(trimmed);
  return Number.isInteger(limit) && limit >= 1 && limit <= 100 ? limit : undefined;
}

function LimitField({
  label,
  value,
  invalid,
  onChange,
}: {
  label: string;
  value: string;
  invalid: boolean;
  onChange: (value: string) => void;
}) {
  return (
    <label className="field account-limit-field">
      <span>{label}</span>
      <span className="account-limit">
        <input
          inputMode="numeric"
          value={value}
          placeholder="-"
          aria-invalid={invalid}
          aria-label={`${label} limit in percent`}
          onChange={(event) => {
            onChange(event.target.value);
          }}
        />
        <span aria-hidden="true">%</span>
      </span>
    </label>
  );
}

function EditAccountDialog({
  account: latest,
  onClose,
}: {
  account: Account;
  onClose: () => void;
}) {
  const [account, refused] = useOpenedItem(latest);
  const [name, setName] = useState(account.name);
  const [five, setFive] = useState(limitText(account.limitFiveHour));
  const [week, setWeek] = useState(limitText(account.limitWeek));
  const update = useUpdateAccount();
  const limitsId = useId();
  const fiveLimit = parseLimit(five);
  const weekLimit = parseLimit(week);
  const trimmed = name.trim();
  const changes = {
    ...(trimmed !== account.name && { name }),
    ...(five.trim() !== limitText(account.limitFiveHour) &&
      fiveLimit !== undefined && { limitFiveHour: fiveLimit }),
    ...(week.trim() !== limitText(account.limitWeek) &&
      weekLimit !== undefined && { limitWeek: weekLimit }),
  };
  const invalid = fiveLimit === undefined || weekLimit === undefined;

  return (
    <FormDialog
      title={`Edit ${account.name}`}
      submitLabel="Save"
      ready={trimmed !== '' && !invalid && Object.keys(changes).length > 0}
      pending={update.isPending}
      dirty={
        name !== account.name ||
        five !== limitText(account.limitFiveHour) ||
        week !== limitText(account.limitWeek)
      }
      onSubmit={() => {
        update.mutate(
          { id: account.id, version: account.version, ...changes },
          { onSuccess: onClose, onError: refused },
        );
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{ACCOUNT_LABEL.name}</span>
        <input
          value={name}
          maxLength={NAME_MAX_LENGTH}
          autoComplete="off"
          onChange={(event) => {
            setName(event.target.value);
          }}
        />
      </label>
      <div className="account-limits" role="group" aria-labelledby={limitsId}>
        <span id={limitsId} className="account-limits-title">
          Usage limits
        </span>
        <p className="field-hint muted">
          Runs stop using the account once it reached a limit. Empty fields set no limit.
        </p>
        <div className="form-row">
          <LimitField
            label="5 hours"
            value={five}
            invalid={fiveLimit === undefined}
            onChange={setFive}
          />
          <LimitField
            label="Week"
            value={week}
            invalid={weekLimit === undefined}
            onChange={setWeek}
          />
        </div>
        {invalid && (
          <p className="form-error" role="alert">
            {LIMIT_MESSAGE}
          </p>
        )}
      </div>
      <FormError message={problemMessage(update.error, MESSAGES, 'Could not save the account.')} />
    </FormDialog>
  );
}

function RunTokenDialog({ account, onClose }: { account: Account; onClose: () => void }) {
  const [token, setToken] = useState('');
  const set = useSetRunToken();
  const { confirmed, needsConfirmation } = useConfirmation();
  const refused = askedForConfirmation(set.error);
  return (
    <FormDialog
      title={`Run token of ${account.name}`}
      hint={
        <>
          Create it in a terminal with <code>claude setup-token</code>. It is kept in the system
          secret store and never shown again.
        </>
      }
      submitLabel="Save token"
      ready={token.trim() !== '' && !needsConfirmation}
      pending={set.isPending}
      dirty={token !== ''}
      onSubmit={() => {
        set.mutate(
          { id: account.id, token: token.trim(), version: account.version },
          { onSuccess: onClose },
        );
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{ACCOUNT_LABEL.runToken}</span>
        <input
          type="password"
          autoComplete="off"
          spellCheck={false}
          value={token}
          placeholder="sk-ant-oat01-..."
          onChange={(event) => {
            setToken(event.target.value);
          }}
        />
      </label>
      {(needsConfirmation || refused) && (
        <>
          <p className="setting-hint">Saving a run token needs a confirmed session.</p>
          <StepUpPanel />
        </>
      )}
      {refused && confirmed && <p role="status">Confirmed - save the token now.</p>}
      <FormError
        message={
          // the confirmation panel says it
          refused ? null : problemMessage(set.error, MESSAGES, 'Could not store the run token.')
        }
      />
    </FormDialog>
  );
}

function RemoveDialog({
  account,
  accountsDir,
  onClose,
}: {
  account: Account;
  accountsDir: string;
  onClose: () => void;
}) {
  const [deleteDir, setDeleteDir] = useState(false);
  const remove = useDeleteAccount();
  const { confirmed, needsConfirmation } = useConfirmation();
  const refused = askedForConfirmation(remove.error);
  const own = account.configDir?.startsWith(accountsDir) === true;

  return (
    <FormDialog
      title={`Remove ${account.name}`}
      hint={
        <>
          Remove <strong>{account.name}</strong>? Its run token is forgotten. This cannot be undone.
        </>
      }
      submitLabel="Remove"
      danger
      ready={!needsConfirmation}
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate(
          { id: account.id, version: account.version, deleteDir: own && deleteDir },
          { onSuccess: onClose },
        );
      }}
      onClose={onClose}
    >
      {own && (
        <label className="check">
          <input
            type="checkbox"
            checked={deleteDir}
            onChange={(event) => {
              setDeleteDir(event.target.checked);
            }}
          />
          <span>Also delete its {KIND_LABEL[account.kind]} folder with the login</span>
        </label>
      )}
      {(needsConfirmation || refused) && (
        <>
          <p className="setting-hint">Removing an account needs a confirmed session.</p>
          <StepUpPanel />
        </>
      )}
      {refused && confirmed && <p role="status">Confirmed - remove the account now.</p>}
      <FormError
        message={
          // the confirmation panel says it
          refused
            ? null
            : problemMessage(remove.error, REMOVE_MESSAGES, 'Could not remove the account.')
        }
      />
    </FormDialog>
  );
}

function ResetSecretsDialog({ onClose }: { onClose: () => void }) {
  const reset = useResetSecrets();
  const { confirmed, needsConfirmation } = useConfirmation();
  const refused = askedForConfirmation(reset.error);
  return (
    <FormDialog
      title="Reset secrets"
      hint="Every stored token of every account is deleted and a new data key is made. This cannot be undone; the tokens must be entered again."
      submitLabel="Reset secrets"
      danger
      ready={!needsConfirmation}
      pending={reset.isPending}
      onSubmit={() => {
        reset.mutate(undefined, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      {(needsConfirmation || refused) && (
        <>
          <p className="setting-hint">Resetting the secrets needs a confirmed session.</p>
          <StepUpPanel />
        </>
      )}
      {refused && confirmed && <p role="status">Confirmed - reset the secrets now.</p>}
      <FormError
        message={
          // the confirmation panel says it
          refused
            ? null
            : problemMessage(reset.error, RESET_MESSAGES, 'Could not reset the secrets.')
        }
      />
    </FormDialog>
  );
}

// Shown while the stored tokens cannot be opened, with the way out.
function LockedSecrets({ secrets }: { secrets: SecretsHealth }) {
  const [resetting, setResetting] = useState(false);
  const cause = secrets.cause ?? null;
  if (cause === 'database-failed') {
    return (
      <Alert tone="warning" title="The stored tokens cannot be checked.">
        {DATABASE_FAILED}
      </Alert>
    );
  }
  if (cause === null || cause === 'store-unreachable') {
    return (
      <Alert tone="warning" title="The stored tokens are locked.">
        {STORE_UNREACHABLE} It is looked up in {secrets.backend}.
      </Alert>
    );
  }
  return (
    <>
      <Alert tone="warning" title="The stored tokens are locked.">
        <p>
          {LOCKED_CAUSE[cause]} The key is looked up in {secrets.backend}. {LOCKED_REMEDY}
        </p>
        <Button
          type="button"
          variant="secondary"
          aria-haspopup="dialog"
          onClick={() => {
            setResetting(true);
          }}
        >
          Reset secrets
        </Button>
      </Alert>
      {resetting && (
        <ResetSecretsDialog
          onClose={() => {
            setResetting(false);
          }}
        />
      )}
    </>
  );
}

function SecretsNotice() {
  const { data } = useQuery(secretsStatusQuery());
  return data?.status === 'locked' ? <LockedSecrets secrets={data} /> : null;
}

function RunTokenLine({ account, onSet }: { account: Account; onSet: () => void }) {
  const clear = useClearRunToken();
  return (
    <div className="account-token">
      <span>{ACCOUNT_LABEL.runToken}</span>
      {account.hasRunToken ? (
        <>
          <Badge>set</Badge>
          <IconButton
            icon="remove"
            disabled={clear.isPending}
            label={`Remove the run token of ${account.name}`}
            onClick={() => {
              clear.mutate({ id: account.id, version: account.version });
            }}
          />
        </>
      ) : (
        <>
          <span className="muted">not set</span>
          <IconButton
            icon="edit"
            aria-haspopup="dialog"
            label={`Set the run token of ${account.name}`}
            onClick={onSet}
          />
        </>
      )}
      <FormError
        message={problemMessage(clear.error, CLEAR_MESSAGES, 'Could not remove the run token.')}
      />
    </div>
  );
}

function limitsText(account: Account): string {
  const five = limitText(account.limitFiveHour);
  const week = limitText(account.limitWeek);
  if (five === '' && week === '') return 'No usage limits';
  return `Limits: 5 hours ${five === '' ? '-' : `${five}%`}, week ${week === '' ? '-' : `${week}%`}`;
}

type RowMode = 'view' | 'edit' | 'token' | 'remove';

function AccountRow({
  account,
  accountsDir,
  status,
}: {
  account: Account;
  accountsDir: string;
  status: AccountStatus | undefined;
}) {
  const [mode, setMode] = useState<RowMode>('view');
  const update = useUpdateAccount();
  const resume = useResumeAccount();
  const paused = account.pausedUntil !== null && account.pausedUntil !== undefined;
  const back = () => {
    setMode('view');
  };

  return (
    <li className={`account-row${account.enabled ? '' : ' off'}`} aria-label={account.name}>
      <div className="account-main">
        <UsageRing account={account} usage={account.enabled ? status?.usage : undefined} />
        <div className="account-overview">
          <h3>{account.name}</h3>
          <UsageLine account={account} status={status} />
          <div className="account-status">
            <Badge>{KIND_LABEL[account.kind]}</Badge>
            {!account.configDir && <Badge>server login</Badge>}
            {!account.enabled && <Badge>disabled</Badge>}
            {account.enabled && account.fallback && <Badge>fallback</Badge>}
            {paused && <Badge tone="waiting">paused until {resetTime(account.pausedUntil)}</Badge>}
          </div>
        </div>
      </div>
      <div className="account-details">
        <div className="account-configuration">
          <span className="account-slug mono" title="Account ID">
            {account.slug}
          </span>
          {account.configDir && (
            <span className="account-dir mono muted" title={account.configDir}>
              {account.configDir}
            </span>
          )}
        </div>
        <div className="account-settings">
          <label className="setting-control account-switch">
            <input
              type="checkbox"
              checked={account.enabled}
              disabled={update.isPending}
              onChange={(event) => {
                update.mutate({
                  id: account.id,
                  enabled: event.target.checked,
                  version: account.version,
                });
              }}
            />
            <span>{ACCOUNT_LABEL.enabled}</span>
          </label>
          <label className="setting-control account-switch">
            <input
              type="checkbox"
              checked={account.fallback}
              disabled={update.isPending || !account.enabled}
              onChange={(event) => {
                update.mutate({
                  id: account.id,
                  fallback: event.target.checked,
                  version: account.version,
                });
              }}
            />
            <span>{ACCOUNT_LABEL.fallback}</span>
          </label>
        </div>
        <span className="account-limit-summary muted">{limitsText(account)}</span>
        <FormError
          message={problemMessage(update.error, MESSAGES, 'Could not save the account.')}
        />
        {account.kind === 'claude' && (
          <RunTokenLine
            account={account}
            onSet={() => {
              setMode('token');
            }}
          />
        )}
      </div>
      <div className="account-tools">
        {account.kind !== 'openrouter' && (
          <LoginBox account={account} login={status?.login} loggedIn={status?.loggedIn ?? null} />
        )}
        <div className="account-actions">
          {paused && (
            <Button
              aria-label={`Resume ${account.name}`}
              disabled={resume.isPending}
              onClick={() => {
                resume.mutate(account.id);
              }}
            >
              Resume
            </Button>
          )}
          <IconButton
            icon="edit"
            aria-haspopup="dialog"
            label={`Edit ${account.name}`}
            onClick={() => {
              setMode('edit');
            }}
          />
          {account.slug !== 'default' && (
            <IconButton
              icon="remove"
              aria-haspopup="dialog"
              label={`Remove ${account.name}`}
              onClick={() => {
                setMode('remove');
              }}
            />
          )}
        </div>
      </div>
      {mode === 'edit' && <EditAccountDialog account={account} onClose={back} />}
      {mode === 'token' && <RunTokenDialog account={account} onClose={back} />}
      {mode === 'remove' && (
        <RemoveDialog account={account} accountsDir={accountsDir} onClose={back} />
      )}
    </li>
  );
}

function AccountList() {
  const accounts = useQuery(accountsQuery());
  const { status, data } = accounts;
  const { data: usage } = useQuery(usageQuery());
  if (status === 'pending') {
    return (
      <SkeletonGroup label="accounts" className="skeleton-stack">
        <Skeleton variant="block" height="56px" />
        <Skeleton variant="block" height="56px" />
      </SkeletonGroup>
    );
  }
  if (status === 'error') {
    return (
      <Alert
        tone="danger"
        title="Could not load the accounts."
        onRetry={() => {
          void accounts.refetch();
        }}
      />
    );
  }
  return (
    <ul className="account-tiles" aria-label="Accounts">
      {data.items.map((account) => (
        <AccountRow
          key={account.id}
          account={account}
          accountsDir={data.accountsDir}
          status={usage?.items.find((entry) => entry.accountId === account.id)}
        />
      ))}
    </ul>
  );
}

export function AccountsSection() {
  const label = useSectionLabel('Accounts');
  const { slot } = useSection();
  const [adding, setAdding] = useState(false);
  const addButton = (
    <IconButton
      icon="add"
      label={ACCOUNT_LABEL.add}
      variant="primary"
      aria-haspopup="dialog"
      onClick={() => {
        setAdding(true);
      }}
    />
  );
  return (
    <Panel as="section" className="accounts-panel page-section" {...label}>
      {slot ? createPortal(addButton, slot) : <div className="account-actions">{addButton}</div>}
      <SecretsNotice />
      <AccountList />
      <p className="account-notice" role="note">
        Using several subscriptions to get around the limits of one may break Anthropic&apos;s
        terms. Use accounts meant for it, such as team seats.
      </p>
      {adding && (
        <AddAccountDialog
          onClose={() => {
            setAdding(false);
          }}
        />
      )}
    </Panel>
  );
}
