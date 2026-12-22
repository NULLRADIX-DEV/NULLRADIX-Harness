import { useId, useState, type ReactNode } from 'react';
import {
  UNLISTED_MODEL,
  dropForeignAccounts,
  effortOptions,
  unlistedModel,
  onlyOf,
  withAgent,
  addCheckStep,
  addLadderStep,
  addProfile,
  addRule,
  addSetupStep,
  changeProfile,
  moveCheckStep,
  moveLadderStep,
  moveProfile,
  moveRule,
  moveSetupStep,
  removeProfile,
  type Agent,
  type DispatcherForm,
  type FieldErrors,
  type ProfileRow,
  type RuleRow,
} from './configForm';
import { AccountPicker, type AccountChoice } from './controls';
import type { DispatcherConfig } from './queries';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { Combobox } from '../../shared/ui/Combobox';
import { Select, type SelectOption } from '../../shared/ui/Select';
import { useCodexModels, useKnownChoices, useModelChoices } from '../knownValues/queries';
import { FormDialog } from '../settings/FormDialog';
import { PRIORITIES } from '../tickets/labels';
import { LABEL } from './labels';

const PROFILE_FIELD = LABEL.profiles;
const RULE_FIELD = LABEL.rules;

export type Edit = (update: (form: DispatcherForm) => DispatcherForm) => void;

interface EditorProps {
  form: DispatcherForm;
  errors: FieldErrors;
  accounts: readonly AccountChoice[];
  edit: Edit;
}

// Messages of every field below `prefix`, in the order of the fields.
function messages(errors: FieldErrors, prefix: string): string[] {
  return Object.entries(errors)
    .filter(
      ([field]) =>
        field === prefix || field.startsWith(`${prefix}.`) || field.startsWith(`${prefix}[`),
    )
    .map(
      ([field, message]) =>
        `${field.slice(prefix.length).replace(/^\./, '') || 'Value'}: ${message}`,
    );
}

// Where the focus goes when a save is refused: a control marked invalid or a list of row problems.
export const PROBLEM_SELECTOR = '[aria-invalid="true"], [data-problem]';

export function firstProblem(root: HTMLElement | null): HTMLElement | undefined {
  return Array.from(root?.querySelectorAll<HTMLElement>(PROBLEM_SELECTOR) ?? []).find(
    (element) => !element.closest('[hidden]'),
  );
}

function RowErrors({ errors, prefix }: { errors: FieldErrors; prefix: string }) {
  const found = messages(errors, prefix);
  if (found.length === 0) return null;
  return (
    <ul className="dispatcher-row-errors" data-problem tabIndex={-1}>
      {found.map((message) => (
        <li key={message} className="form-error" role="alert">
          {message}
        </li>
      ))}
    </ul>
  );
}

export function profileOptions(
  names: readonly string[],
  value: string,
  empty?: string,
): SelectOption[] {
  const unknown = value.trim() !== '' && !names.includes(value.trim());
  return [
    ...(empty === undefined ? [] : [{ value: '', label: empty }]),
    ...(unknown ? [{ value, label: `(missing: ${value})` }] : []),
    ...names.map((name) => ({ value: name, label: name })),
  ];
}

export function profileNames(form: DispatcherForm): string[] {
  return [
    ...new Set(form.profiles.map((profile) => profile.name.trim()).filter((name) => name !== '')),
  ];
}

function Move({
  label,
  at,
  count,
  onMove,
}: {
  label: string;
  at: number;
  count: number;
  onMove: (to: number) => void;
}) {
  return (
    <>
      <Button
        type="button"
        disabled={at === 0}
        aria-label={`Move ${label} up`}
        onClick={() => {
          onMove(at - 1);
        }}
      >
        Up
      </Button>
      <Button
        type="button"
        disabled={at === count - 1}
        aria-label={`Move ${label} down`}
        onClick={() => {
          onMove(at + 1);
        }}
      >
        Down
      </Button>
    </>
  );
}

type ProfileFields = Omit<ProfileRow, 'key' | 'id' | 'ref'>;

function profileFields({
  name,
  agent,
  model,
  effort,
  thinking,
  fallback,
  maxTurns,
  timeoutMinutes,
  accounts,
}: ProfileRow) {
  return { name, agent, model, effort, thinking, fallback, maxTurns, timeoutMinutes, accounts };
}

const AGENTS: SelectOption[] = [
  { value: 'claude', label: 'Claude' },
  { value: 'codex', label: 'Codex' },
];

const AGENT_LABEL: Record<Agent, string> = { claude: 'Claude', codex: 'Codex' };

function accountsText(
  value: readonly string[],
  accounts: readonly AccountChoice[],
  empty: string,
): string {
  if (value.length === 0) return empty;
  return value
    .map((slug) => accounts.find((account) => account.slug === slug)?.name ?? slug)
    .join(', ');
}

// Edits a copy of one profile; Apply hands it to the form and the form saves it with the rest.
function ProfileDialog({
  title,
  initial,
  accounts,
  others,
  codexModel,
  codexEffort,
  onApply,
  onClose,
}: {
  title: string;
  initial: ProfileFields;
  accounts: readonly AccountChoice[];
  // the model and effort of the Codex settings, for a Codex profile without its own
  codexModel: string;
  codexEffort: string;
  // the other profiles, which a fallback can point to
  others: readonly { name: string; fallback: string }[];
  onApply: (fields: ProfileFields) => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(initial);
  const modelId = useId();
  const unlistedId = useId();
  const models = useModelChoices(draft.agent);
  const catalog = useCodexModels();
  const unlisted = unlistedModel(draft.agent, draft.model, catalog);
  const runsOn = draft.model.trim() === '' ? codexModel : draft.model;
  const set = (patch: Partial<ProfileFields>) => {
    setDraft((current) => ({ ...current, ...patch }));
  };
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);
  const own = accounts.filter((account) => account.kind === draft.agent);
  const kinds = new Map(accounts.map((account) => [account.slug, account.kind]));
  // one hop only: a target has no fallback of its own; a chosen one stays listed to show it
  const fallbacks = [
    ...new Set(
      others
        .filter(
          (other) =>
            other.name !== draft.name.trim() &&
            (other.fallback.trim() === '' || other.name === draft.fallback),
        )
        .map((other) => other.name),
    ),
  ];
  return (
    <FormDialog
      title={title}
      hint={`Empty fields use the defaults of ${draft.agent === 'codex' ? 'Codex' : 'Claude Code'}. Changes count once the dispatcher settings are saved.`}
      submitLabel="Apply"
      ready={draft.name.trim() !== ''}
      pending={false}
      dirty={dirty}
      onSubmit={() => {
        onApply(draft);
        onClose();
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{PROFILE_FIELD.name}</span>
        <input
          value={draft.name}
          autoComplete="off"
          onChange={(event) => {
            set({ name: event.target.value });
          }}
        />
      </label>
      <div className="form-row dispatcher-dialog-row">
        <label className="field">
          <span>{PROFILE_FIELD.agent}</span>
          <Select
            value={draft.agent}
            options={AGENTS}
            onChange={(value) => {
              const agent = value === 'codex' ? 'codex' : 'claude';
              if (agent !== draft.agent) set({ agent, ...withAgent(draft, agent, kinds) });
            }}
          />
        </label>
        <label className="field">
          <span>{PROFILE_FIELD.fallback}</span>
          <Select
            value={draft.fallback}
            options={profileOptions(fallbacks, draft.fallback, 'None')}
            onChange={(fallback) => {
              set({ fallback });
            }}
          />
        </label>
      </div>
      <div className="form-row dispatcher-dialog-row">
        <div className="field">
          <label htmlFor={modelId}>{PROFILE_FIELD.model}</label>
          <Combobox
            id={modelId}
            aria-label={PROFILE_FIELD.model}
            value={draft.model}
            options={models.options}
            hints={models.hints}
            problem={models.problem}
            marksNew={false}
            aria-describedby={unlisted ? unlistedId : undefined}
            placeholder={draft.agent === 'codex' ? 'Codex setting' : 'sonnet, opus ...'}
            onChange={(model) => {
              set({ model });
            }}
          />
          {unlisted && (
            <small id={unlistedId} className="field-hint muted">
              {UNLISTED_MODEL}
            </small>
          )}
        </div>
        <label className="field">
          <span>{PROFILE_FIELD.effort}</span>
          <Select
            value={draft.effort}
            options={effortOptions(draft.agent, runsOn, catalog, draft.effort, codexEffort)}
            onChange={(effort) => {
              set({ effort });
            }}
          />
        </label>
      </div>
      <label className="field">
        <span>{PROFILE_FIELD.thinking}</span>
        <Select
          value={draft.thinking}
          options={[
            { value: 'default', label: 'Default' },
            // Neither CLI can switch thinking off today, so the server refuses it.
            { value: 'off', label: 'Off (not supported)', disabled: true },
          ]}
          onChange={(thinking) => {
            set({ thinking: thinking === 'off' ? 'off' : 'default' });
          }}
        />
      </label>
      <div className="form-row dispatcher-dialog-row">
        <label className="field">
          <span>{PROFILE_FIELD.turns}</span>
          <input
            inputMode="numeric"
            value={draft.maxTurns}
            onChange={(event) => {
              set({ maxTurns: event.target.value });
            }}
          />
          {draft.agent === 'codex' && (
            <small className="field-hint muted">Codex has no turn limit, so this is ignored.</small>
          )}
        </label>
        <label className="field">
          <span>{PROFILE_FIELD.minutes}</span>
          <input
            inputMode="numeric"
            value={draft.timeoutMinutes}
            onChange={(event) => {
              set({ timeoutMinutes: event.target.value });
            }}
          />
        </label>
      </div>
      <div className="field">
        <span>{PROFILE_FIELD.accounts}</span>
        <AccountPicker
          label={PROFILE_FIELD.accounts}
          value={draft.accounts}
          accounts={own}
          emptyText="any"
          onChange={(value) => {
            set({ accounts: value });
          }}
        />
      </div>
    </FormDialog>
  );
}

function RowActions({
  label,
  at,
  count,
  onEdit,
  onMove,
  onRemove,
}: {
  label: string;
  at: number;
  count: number;
  onEdit: () => void;
  onMove: (to: number) => void;
  onRemove: () => void;
}) {
  return (
    <span className="dispatcher-actions">
      <IconButton icon="edit" aria-haspopup="dialog" label={`Edit ${label}`} onClick={onEdit} />
      <Move label={label} at={at} count={count} onMove={onMove} />
      <Button aria-label={`Remove ${label}`} onClick={onRemove}>
        Remove
      </Button>
    </span>
  );
}

export function ProfilesEditor({
  form,
  errors,
  accounts,
  edit,
  defaults,
}: EditorProps & { defaults: DispatcherConfig }) {
  // the key of the profile in the dialog, or null for a new one
  const [open, setOpen] = useState<{ key: number | null } | null>(null);
  const shown =
    open === null
      ? undefined
      : open.key === null
        ? addProfile(form, defaults).profiles.at(-1)
        : form.profiles.find((profile) => profile.key === open.key);
  const close = () => {
    setOpen(null);
  };
  return (
    <div className="dispatcher-table summary">
      <div className="dispatcher-row profile head" aria-hidden="true">
        <span>{PROFILE_FIELD.name}</span>
        <span>{PROFILE_FIELD.model}</span>
        <span>{PROFILE_FIELD.effort}</span>
        <span>{PROFILE_FIELD.turns}</span>
        <span>{PROFILE_FIELD.minutes}</span>
        <span>{PROFILE_FIELD.accounts}</span>
        <span />
      </div>
      <ul className="dispatcher-rows" aria-label="Profiles">
        {form.profiles.map((profile, at) => {
          const label = `profile ${String(at + 1)}`;
          return (
            <li key={profile.key} className="dispatcher-item" aria-label={label}>
              <div className="dispatcher-row profile">
                <span className="dispatcher-profile-name">
                  <strong className="dispatcher-cell">{profile.name || '-'}</strong>
                  <Badge size="sm" tone={profile.agent === 'codex' ? 'accent' : 'neutral'}>
                    {AGENT_LABEL[profile.agent]}
                  </Badge>
                  {profile.fallback !== '' && (
                    <Badge size="sm">{`fallback: ${profile.fallback}`}</Badge>
                  )}
                </span>
                <span className="dispatcher-cell">{profile.model || 'default'}</span>
                <span className="dispatcher-cell">{profile.effort || 'default'}</span>
                <span className="dispatcher-cell">{profile.maxTurns || '-'}</span>
                <span className="dispatcher-cell">{profile.timeoutMinutes || '-'}</span>
                <span className="dispatcher-cell">
                  {accountsText(profile.accounts, accounts, 'any')}
                </span>
                <RowActions
                  label={label}
                  at={at}
                  count={form.profiles.length}
                  onEdit={() => {
                    setOpen({ key: profile.key });
                  }}
                  onMove={(to) => {
                    edit((current) => moveProfile(current, at, to));
                  }}
                  onRemove={() => {
                    edit((current) => removeProfile(current, profile.key));
                  }}
                />
              </div>
              <RowErrors errors={errors} prefix={`profiles[${String(at)}]`} />
            </li>
          );
        })}
      </ul>
      <div>
        <IconButton
          icon="add"
          label="Add profile"
          aria-haspopup="dialog"
          onClick={() => {
            setOpen({ key: null });
          }}
        />
      </div>
      {open !== null && shown !== undefined && (
        <ProfileDialog
          title={open.key === null ? 'New profile' : `Edit profile ${shown.name || ''}`.trim()}
          initial={profileFields(shown)}
          accounts={accounts}
          codexModel={form.codexModel}
          codexEffort={form.codexEffort}
          others={form.profiles
            .filter((profile) => profile.key !== open.key && profile.name.trim() !== '')
            .map((profile) => ({ name: profile.name.trim(), fallback: profile.fallback }))}
          onApply={(fields) => {
            edit((current) => {
              if (open.key !== null) {
                const before = current.profiles.find((profile) => profile.key === open.key);
                const changed = changeProfile(current, open.key, fields);
                if (before === undefined || before.agent === fields.agent) return changed;
                const kinds = new Map(accounts.map((account) => [account.slug, account.kind]));
                return dropForeignAccounts(changed, fields.name.trim(), fields.agent, kinds);
              }
              const added = addProfile(current, defaults);
              const fresh = added.profiles.at(-1);
              return fresh === undefined ? added : changeProfile(added, fresh.key, fields);
            });
          }}
          onClose={close}
        />
      )}
    </div>
  );
}

export function LadderEditor({ form, errors, edit }: Omit<EditorProps, 'accounts'>) {
  const names = profileNames(form);
  return (
    <div className="dispatcher-table">
      <ol className="dispatcher-rows" aria-label="Escalation ladder">
        {form.ladder.map((step, at) => {
          const label = `step ${String(at + 1)}`;
          return (
            <li key={step.key} className="dispatcher-item">
              <div className="dispatcher-row ladder">
                <span className="muted">{at + 1}.</span>
                <Select
                  aria-label={`Ladder ${label} profile`}
                  value={step.profile}
                  options={profileOptions(names, step.profile, '-')}
                  onChange={(profile) => {
                    edit((current) => ({
                      ...current,
                      ladder: current.ladder.map((item) =>
                        item.key === step.key ? { ...item, profile } : item,
                      ),
                    }));
                  }}
                />
                <span className="dispatcher-actions">
                  <Move
                    label={`ladder ${label}`}
                    at={at}
                    count={form.ladder.length}
                    onMove={(to) => {
                      edit((current) => moveLadderStep(current, at, to));
                    }}
                  />
                  <Button
                    type="button"
                    aria-label={`Remove ladder ${label}`}
                    onClick={() => {
                      edit((current) => ({
                        ...current,
                        ladder: current.ladder.filter((item) => item.key !== step.key),
                      }));
                    }}
                  >
                    Remove
                  </Button>
                </span>
              </div>
              <RowErrors errors={errors} prefix={`ladder[${String(at)}]`} />
            </li>
          );
        })}
      </ol>
      <div>
        <IconButton
          icon="add"
          label="Add step"
          type="button"
          onClick={() => {
            edit(addLadderStep);
          }}
        />
      </div>
    </div>
  );
}

type RuleFields = Omit<RuleRow, 'key' | 'id'>;

function ruleFields({ labels, priorities, filesMin, planMinChars, profile, accounts }: RuleRow) {
  return { labels, priorities, filesMin, planMinChars, profile, accounts };
}

function RuleDialog({
  title,
  initial,
  names,
  agents,
  accounts,
  onApply,
  onClose,
}: {
  title: string;
  initial: RuleFields;
  names: readonly string[];
  agents: ReadonlyMap<string, Agent>;
  accounts: readonly AccountChoice[];
  onApply: (fields: RuleFields) => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(initial);
  // only the accounts of the agent that runs the profile can take the ticket
  const agent = agents.get(draft.profile.trim());
  const listed = agent === undefined ? accounts : accounts.filter((item) => item.kind === agent);
  const labelsId = useId();
  const priorityId = useId();
  const labels = useKnownChoices('labels');
  const set = (patch: Partial<RuleFields>) => {
    setDraft((current) => ({ ...current, ...patch }));
  };
  const field = (
    label: string,
    value: string,
    patch: (value: string) => Partial<RuleFields>,
  ): ReactNode => (
    <label className="field">
      <span>{label}</span>
      <input
        value={value}
        inputMode="numeric"
        autoComplete="off"
        onChange={(event) => {
          set(patch(event.target.value));
        }}
      />
    </label>
  );
  return (
    <FormDialog
      title={title}
      hint="All set conditions must hold. Changes count once the dispatcher settings are saved."
      submitLabel="Apply"
      ready
      pending={false}
      dirty={JSON.stringify(draft) !== JSON.stringify(initial)}
      onSubmit={() => {
        onApply(draft);
        onClose();
      }}
      onClose={onClose}
    >
      <div className="form-row dispatcher-dialog-row">
        <div className="field">
          <label htmlFor={labelsId}>{RULE_FIELD.labels}</label>
          <Combobox
            id={labelsId}
            aria-label={RULE_FIELD.labels}
            value={draft.labels}
            options={labels.options}
            problem={labels.problem}
            separator=","
            placeholder="docs, typo"
            onChange={(text) => {
              set({ labels: text });
            }}
          />
        </div>
        <div className="field">
          <label htmlFor={priorityId}>{RULE_FIELD.priorities}</label>
          <Combobox
            id={priorityId}
            aria-label={RULE_FIELD.priorities}
            value={draft.priorities}
            options={PRIORITIES}
            separator=","
            placeholder="urgent"
            onChange={(priorities) => {
              set({ priorities });
            }}
          />
        </div>
      </div>
      <div className="form-row dispatcher-dialog-row">
        {field(RULE_FIELD.files, draft.filesMin, (filesMin) => ({ filesMin }))}
        {field(RULE_FIELD.plan, draft.planMinChars, (planMinChars) => ({ planMinChars }))}
      </div>
      <label className="field">
        <span>{RULE_FIELD.profile}</span>
        <Select
          value={draft.profile}
          options={profileOptions(names, draft.profile, '-')}
          onChange={(profile) => {
            const next = agents.get(profile.trim());
            const kinds = new Map(accounts.map((account) => [account.slug, account.kind]));
            set({
              profile,
              ...(next === undefined ? {} : { accounts: onlyOf(draft.accounts, next, kinds) }),
            });
          }}
        />
      </label>
      <div className="field">
        <span>{RULE_FIELD.accounts}</span>
        <AccountPicker
          label={RULE_FIELD.accounts}
          value={draft.accounts}
          accounts={listed}
          emptyText="as profile"
          onChange={(value) => {
            set({ accounts: value });
          }}
        />
      </div>
    </FormDialog>
  );
}

export function RulesEditor({ form, errors, accounts, edit }: EditorProps) {
  const names = profileNames(form);
  const [open, setOpen] = useState<{ key: number | null } | null>(null);
  const shown =
    open === null
      ? undefined
      : open.key === null
        ? addRule(form).rules.at(-1)
        : form.rules.find((rule) => rule.key === open.key);
  return (
    <div className="dispatcher-table summary">
      <div className="dispatcher-row rule head" aria-hidden="true">
        <span>{RULE_FIELD.labels}</span>
        <span>{RULE_FIELD.priorities}</span>
        <span>{RULE_FIELD.files}</span>
        <span>{RULE_FIELD.plan}</span>
        <span>{RULE_FIELD.profile}</span>
        <span>{RULE_FIELD.accounts}</span>
        <span />
      </div>
      <ul className="dispatcher-rows" aria-label="Rules">
        {form.rules.map((rule, at) => {
          const label = `rule ${String(at + 1)}`;
          return (
            <li key={rule.key} className="dispatcher-item" aria-label={label}>
              <div className="dispatcher-row rule">
                <span className="dispatcher-cell">{rule.labels || 'any'}</span>
                <span className="dispatcher-cell">{rule.priorities || 'any'}</span>
                <span className="dispatcher-cell">{rule.filesMin || '-'}</span>
                <span className="dispatcher-cell">{rule.planMinChars || '-'}</span>
                <strong className="dispatcher-cell">{rule.profile || '-'}</strong>
                <span className="dispatcher-cell">
                  {accountsText(rule.accounts, accounts, 'as profile')}
                </span>
                <RowActions
                  label={label}
                  at={at}
                  count={form.rules.length}
                  onEdit={() => {
                    setOpen({ key: rule.key });
                  }}
                  onMove={(to) => {
                    edit((current) => moveRule(current, at, to));
                  }}
                  onRemove={() => {
                    edit((current) => ({
                      ...current,
                      rules: current.rules.filter((item) => item.key !== rule.key),
                    }));
                  }}
                />
              </div>
              <RowErrors errors={errors} prefix={`rules[${String(at)}]`} />
            </li>
          );
        })}
      </ul>
      <div>
        <IconButton
          icon="add"
          label="Add rule"
          aria-haspopup="dialog"
          onClick={() => {
            setOpen({ key: null });
          }}
        />
      </div>
      {open !== null && shown !== undefined && (
        <RuleDialog
          title={
            open.key === null
              ? 'New rule'
              : `Edit rule ${String(form.rules.findIndex((rule) => rule.key === open.key) + 1)}`
          }
          initial={ruleFields(shown)}
          names={names}
          agents={new Map(form.profiles.map((profile) => [profile.name.trim(), profile.agent]))}
          accounts={accounts}
          onApply={(fields) => {
            edit((current) => {
              const target = open.key === null ? addRule(current) : current;
              const key = open.key ?? target.rules.at(-1)?.key;
              return {
                ...target,
                rules: target.rules.map((item) =>
                  item.key === key ? { ...item, ...fields } : item,
                ),
              };
            });
          }}
          onClose={() => {
            setOpen(null);
          }}
        />
      )}
    </div>
  );
}

export function SetupStepsEditor({ form, errors, edit }: Omit<EditorProps, 'accounts'>) {
  return (
    <div className="dispatcher-table">
      <ol className="dispatcher-rows" aria-label="Worktree setup steps">
        {form.worktreeSetup.map((step, at) => {
          const n = String(at + 1);
          const set = (patch: Partial<Omit<(typeof form.worktreeSetup)[number], 'key'>>) => {
            edit((current) => ({
              ...current,
              worktreeSetup: current.worktreeSetup.map((item) =>
                item.key === step.key ? { ...item, ...patch } : item,
              ),
            }));
          };
          return (
            <li key={step.key} className="dispatcher-item">
              <div className="dispatcher-row setup">
                <span className="muted">{n}.</span>
                <input
                  aria-label={`Setup step ${n} folder`}
                  value={step.cwd}
                  placeholder=". (worktree root)"
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => {
                    set({ cwd: event.target.value });
                  }}
                />
                <input
                  className="mono"
                  aria-label={`Setup step ${n} command`}
                  value={step.run}
                  placeholder="npm ci"
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => {
                    set({ run: event.target.value });
                  }}
                />
                <span className="dispatcher-actions">
                  <Move
                    label={`setup step ${n}`}
                    at={at}
                    count={form.worktreeSetup.length}
                    onMove={(to) => {
                      edit((current) => moveSetupStep(current, at, to));
                    }}
                  />
                  <Button
                    type="button"
                    aria-label={`Remove setup step ${n}`}
                    onClick={() => {
                      edit((current) => ({
                        ...current,
                        worktreeSetup: current.worktreeSetup.filter(
                          (item) => item.key !== step.key,
                        ),
                      }));
                    }}
                  >
                    Remove
                  </Button>
                </span>
              </div>
              <RowErrors errors={errors} prefix={`worktreeSetup[${String(at)}]`} />
            </li>
          );
        })}
      </ol>
      {errors['worktreeSetup'] !== undefined && (
        <p className="form-error" role="alert" data-problem tabIndex={-1}>
          {errors['worktreeSetup']}
        </p>
      )}
      <div>
        <IconButton
          icon="add"
          label="Add setup step"
          type="button"
          onClick={() => {
            edit(addSetupStep);
          }}
        />
      </div>
    </div>
  );
}

export function ChecksEditor({ form, errors, edit }: Omit<EditorProps, 'accounts'>) {
  return (
    <div className="dispatcher-table">
      <ol className="dispatcher-rows" aria-label="Project checks">
        {form.checks.map((step, at) => {
          const n = String(at + 1);
          const set = (patch: Partial<Omit<(typeof form.checks)[number], 'key'>>) => {
            edit((current) => ({
              ...current,
              checks: current.checks.map((item) =>
                item.key === step.key ? { ...item, ...patch } : item,
              ),
            }));
          };
          return (
            <li key={step.key} className="dispatcher-item">
              <div className="dispatcher-row check">
                <span className="muted">{n}.</span>
                <input
                  aria-label={`Check ${n} folder`}
                  value={step.cwd}
                  placeholder=". (worktree root)"
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => {
                    set({ cwd: event.target.value });
                  }}
                />
                <input
                  className="mono"
                  aria-label={`Check ${n} command`}
                  value={step.run}
                  placeholder="cargo test"
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => {
                    set({ run: event.target.value });
                  }}
                />
                <label className="dispatcher-required">
                  <input
                    type="checkbox"
                    aria-label={`Check ${n} required`}
                    checked={step.required}
                    onChange={(event) => {
                      set({ required: event.target.checked });
                    }}
                  />
                  Required
                </label>
                <input
                  aria-label={`Check ${n} timeout in minutes`}
                  inputMode="numeric"
                  value={step.timeoutMinutes}
                  onChange={(event) => {
                    set({ timeoutMinutes: event.target.value });
                  }}
                />
                <span className="dispatcher-actions">
                  <Move
                    label={`check ${n}`}
                    at={at}
                    count={form.checks.length}
                    onMove={(to) => {
                      edit((current) => moveCheckStep(current, at, to));
                    }}
                  />
                  <Button
                    type="button"
                    aria-label={`Remove check ${n}`}
                    onClick={() => {
                      edit((current) => ({
                        ...current,
                        checks: current.checks.filter((item) => item.key !== step.key),
                      }));
                    }}
                  >
                    Remove
                  </Button>
                </span>
              </div>
              <RowErrors errors={errors} prefix={`checks[${String(at)}]`} />
            </li>
          );
        })}
      </ol>
      {errors['checks'] !== undefined && (
        <p className="form-error" role="alert" data-problem tabIndex={-1}>
          {errors['checks']}
        </p>
      )}
      <div>
        <IconButton
          icon="add"
          label="Add check"
          type="button"
          onClick={() => {
            edit(addCheckStep);
          }}
        />
      </div>
    </div>
  );
}
