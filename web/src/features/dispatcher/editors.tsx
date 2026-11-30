import type { ReactNode } from 'react';
import {
  EFFORT_LEVELS,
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
  type DispatcherForm,
  type FieldErrors,
} from './configForm';
import { AccountPicker, type AccountChoice } from './controls';
import type { DispatcherConfig } from './queries';
import { Button } from '../../shared/ui/Button';
import { Combobox } from '../../shared/ui/Combobox';
import { useKnownChoices } from '../knownValues/queries';
import { PRIORITIES } from '../tickets/labels';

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

export function ProfileOptions({
  names,
  value,
  empty,
}: {
  names: readonly string[];
  value: string;
  empty?: string;
}) {
  const unknown = value.trim() !== '' && !names.includes(value.trim());
  return (
    <>
      {empty !== undefined && <option value="">{empty}</option>}
      {unknown && <option value={value}>{`(missing: ${value})`}</option>}
      {names.map((name) => (
        <option key={name} value={name}>
          {name}
        </option>
      ))}
    </>
  );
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

export function ProfilesEditor({
  form,
  errors,
  accounts,
  edit,
  defaults,
}: EditorProps & { defaults: DispatcherConfig }) {
  const models = useKnownChoices('models');
  return (
    <div className="dispatcher-table">
      <div className="dispatcher-row profile head" aria-hidden="true">
        <span>Name</span>
        <span>Model</span>
        <span>Effort</span>
        <span>Turns</span>
        <span>Minutes</span>
        <span>Accounts</span>
        <span />
      </div>
      <ul className="dispatcher-rows" aria-label="Profiles">
        {form.profiles.map((profile, at) => {
          const label = `profile ${String(at + 1)}`;
          const path = `profiles[${String(at)}]`;
          const set = (patch: Parameters<typeof changeProfile>[2]) => {
            edit((current) => changeProfile(current, profile.key, patch));
          };
          return (
            <li key={profile.key} className="dispatcher-item">
              <div className="dispatcher-row profile">
                <input
                  aria-label={`Profile ${String(at + 1)} name`}
                  value={profile.name}
                  autoComplete="off"
                  onChange={(event) => {
                    set({ name: event.target.value });
                  }}
                />
                <Combobox
                  aria-label={`Profile ${String(at + 1)} model`}
                  value={profile.model}
                  options={models.options}
                  problem={models.problem}
                  marksNew={false}
                  placeholder="sonnet, opus ..."
                  onChange={(model) => {
                    set({ model });
                  }}
                />
                <select
                  aria-label={`Profile ${String(at + 1)} effort`}
                  value={profile.effort}
                  onChange={(event) => {
                    set({ effort: event.target.value });
                  }}
                >
                  <option value="">Default</option>
                  {EFFORT_LEVELS.map((level) => (
                    <option key={level} value={level}>
                      {level}
                    </option>
                  ))}
                </select>
                <input
                  aria-label={`Profile ${String(at + 1)} turns`}
                  inputMode="numeric"
                  value={profile.maxTurns}
                  onChange={(event) => {
                    set({ maxTurns: event.target.value });
                  }}
                />
                <input
                  aria-label={`Profile ${String(at + 1)} minutes`}
                  inputMode="numeric"
                  value={profile.timeoutMinutes}
                  onChange={(event) => {
                    set({ timeoutMinutes: event.target.value });
                  }}
                />
                <AccountPicker
                  label={`Profile ${String(at + 1)} accounts`}
                  value={profile.accounts}
                  accounts={accounts}
                  emptyText="any"
                  onChange={(value) => {
                    set({ accounts: value });
                  }}
                />
                <span className="dispatcher-actions">
                  <Move
                    label={label}
                    at={at}
                    count={form.profiles.length}
                    onMove={(to) => {
                      edit((current) => moveProfile(current, at, to));
                    }}
                  />
                  <Button
                    type="button"
                    aria-label={`Remove ${label}`}
                    onClick={() => {
                      edit((current) => removeProfile(current, profile.key));
                    }}
                  >
                    Remove
                  </Button>
                </span>
              </div>
              <RowErrors errors={errors} prefix={path} />
            </li>
          );
        })}
      </ul>
      <div>
        <Button
          type="button"
          onClick={() => {
            edit((current) => addProfile(current, defaults));
          }}
        >
          Add profile
        </Button>
      </div>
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
                <select
                  aria-label={`Ladder ${label} profile`}
                  value={step.profile}
                  onChange={(event) => {
                    const profile = event.target.value;
                    edit((current) => ({
                      ...current,
                      ladder: current.ladder.map((item) =>
                        item.key === step.key ? { ...item, profile } : item,
                      ),
                    }));
                  }}
                >
                  <ProfileOptions names={names} value={step.profile} empty="-" />
                </select>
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
        <Button
          type="button"
          onClick={() => {
            edit(addLadderStep);
          }}
        >
          Add step
        </Button>
      </div>
    </div>
  );
}

export function RulesEditor({ form, errors, accounts, edit }: EditorProps) {
  const names = profileNames(form);
  const labels = useKnownChoices('labels');
  return (
    <div className="dispatcher-table">
      <div className="dispatcher-row rule head" aria-hidden="true">
        <span>Labels (any)</span>
        <span>Priority</span>
        <span>Files from</span>
        <span>Plan chars from</span>
        <span>Profile</span>
        <span>Accounts</span>
        <span />
      </div>
      <ul className="dispatcher-rows" aria-label="Rules">
        {form.rules.map((rule, at) => {
          const n = String(at + 1);
          const set = (patch: Partial<Omit<(typeof form.rules)[number], 'key'>>) => {
            edit((current) => ({
              ...current,
              rules: current.rules.map((item) =>
                item.key === rule.key ? { ...item, ...patch } : item,
              ),
            }));
          };
          const field = (
            label: string,
            value: string,
            patch: (value: string) => Parameters<typeof set>[0],
            options: { placeholder?: string; numeric?: boolean } = {},
          ): ReactNode => (
            <input
              aria-label={`Rule ${n} ${label}`}
              value={value}
              placeholder={options.placeholder}
              inputMode={options.numeric === true ? 'numeric' : undefined}
              autoComplete="off"
              onChange={(event) => {
                set(patch(event.target.value));
              }}
            />
          );
          return (
            <li key={rule.key} className="dispatcher-item">
              <div className="dispatcher-row rule">
                <Combobox
                  aria-label={`Rule ${n} labels`}
                  value={rule.labels}
                  options={labels.options}
                  problem={labels.problem}
                  separator=","
                  placeholder="docs, typo"
                  onChange={(text) => {
                    set({ labels: text });
                  }}
                />
                <Combobox
                  aria-label={`Rule ${n} priorities`}
                  value={rule.priorities}
                  options={PRIORITIES}
                  separator=","
                  placeholder="urgent"
                  onChange={(priorities) => {
                    set({ priorities });
                  }}
                />
                {field('files', rule.filesMin, (filesMin) => ({ filesMin }), { numeric: true })}
                {field('plan characters', rule.planMinChars, (planMinChars) => ({ planMinChars }), {
                  numeric: true,
                })}
                <select
                  aria-label={`Rule ${n} profile`}
                  value={rule.profile}
                  onChange={(event) => {
                    set({ profile: event.target.value });
                  }}
                >
                  <ProfileOptions names={names} value={rule.profile} empty="-" />
                </select>
                <AccountPicker
                  label={`Rule ${n} accounts`}
                  value={rule.accounts}
                  accounts={accounts}
                  emptyText="as profile"
                  onChange={(value) => {
                    set({ accounts: value });
                  }}
                />
                <span className="dispatcher-actions">
                  <Move
                    label={`rule ${n}`}
                    at={at}
                    count={form.rules.length}
                    onMove={(to) => {
                      edit((current) => moveRule(current, at, to));
                    }}
                  />
                  <Button
                    type="button"
                    aria-label={`Remove rule ${n}`}
                    onClick={() => {
                      edit((current) => ({
                        ...current,
                        rules: current.rules.filter((item) => item.key !== rule.key),
                      }));
                    }}
                  >
                    Remove
                  </Button>
                </span>
              </div>
              <RowErrors errors={errors} prefix={`rules[${String(at)}]`} />
            </li>
          );
        })}
      </ul>
      <div>
        <Button
          type="button"
          onClick={() => {
            edit(addRule);
          }}
        >
          Add rule
        </Button>
      </div>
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
        <Button
          type="button"
          onClick={() => {
            edit(addSetupStep);
          }}
        >
          Add setup step
        </Button>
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
        <Button
          type="button"
          onClick={() => {
            edit(addCheckStep);
          }}
        >
          Add check
        </Button>
      </div>
    </div>
  );
}
