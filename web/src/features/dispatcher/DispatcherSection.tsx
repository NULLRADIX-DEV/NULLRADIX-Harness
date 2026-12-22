import { useQuery } from '@tanstack/react-query';
import { useEffect, useMemo, useRef, useState, type ReactNode, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { FormError } from '../../shared/ui/FormError';
import { accountsQuery } from '../accounts/queries';
import { useCodexModels, useKnownChoices, useModelChoices } from '../knownValues/queries';
import {
  UNLISTED_MODEL,
  checkForm,
  effortOptions,
  toConfig,
  toForm,
  unlistedModel,
  type DispatcherForm,
  type FieldErrors,
} from './configForm';
import {
  AreaSetting,
  CheckSetting,
  NumberSetting,
  SelectSetting,
  TextSetting,
  type AccountChoice,
} from './controls';
import {
  ChecksEditor,
  LadderEditor,
  profileOptions,
  ProfilesEditor,
  RulesEditor,
  SetupStepsEditor,
  firstProblem,
  profileNames,
  type Edit,
} from './editors';
import { PromptsEditor } from './PromptsEditor';
import {
  dispatcherConfigQuery,
  useSaveDispatcherConfig,
  type DispatcherConfigView,
} from './queries';
import { SaveStatus, type SaveState } from '../settings/SaveStatus';
import { useFlaggedSubs, useSection } from '../settings/sectionContext';
import { useUnsavedChanges } from '../settings/unsaved';
import { STEP_UP_HOW, StepUpPanel } from '../stepUp/StepUpPanel';
import { FORM_LABEL, GROUP, LABEL } from './labels';
import { firstPageOf, pageOfField, pageOfGroup, shownPage } from './pages';
import './dispatcher.css';
import { Button } from '../../shared/ui/Button';
import { Panel } from '../../shared/ui/Panel';

export const CONFLICT_MESSAGE =
  'The dispatcher configuration changed in the meantime. Reload to see the new version.';
export const INVALID_MESSAGE =
  'Some fields are not valid. They are marked, and the pages that hold them in the navigation.';

const MESSAGES = {
  'version-conflict': CONFLICT_MESSAGE,
  'dispatcher-config-invalid': INVALID_MESSAGE,
  'step-up-required': `The fields that run commands are marked. ${STEP_UP_HOW}`,
  'command-change-needs-person':
    'Only the person in the app can change the fields that are marked.',
};

function serverErrors(error: unknown): FieldErrors {
  if (!(error instanceof ApiProblemError)) return {};
  const found: Record<string, string> = {};
  // one field holds all the arguments; the daemon names the one that is wrong
  for (const issue of error.fields) {
    found[issue.field.replace(/^((?:claude|codex)\.extraArgs)\[\d+\]$/, '$1')] ??= issue.message;
  }
  return found;
}

function useDispatcherPage() {
  return shownPage(useSection().sub);
}

// Hidden groups stay mounted: edits survive a change of sub-page.
function Group({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  const shown = pageOfGroup(title) === useDispatcherPage().id;
  return (
    <section className="dispatcher-group" hidden={!shown}>
      <h4>{title}</h4>
      {hint !== undefined && <p className="field-hint muted">{hint}</p>}
      {children}
    </section>
  );
}

interface FormProps {
  form: DispatcherForm;
  errors: FieldErrors;
  accounts: readonly AccountChoice[];
  edit: Edit;
}

function Operation({ form, errors, edit }: FormProps) {
  const labels = useKnownChoices('labels');
  const set = <K extends keyof DispatcherForm>(key: K, value: DispatcherForm[K]) => {
    edit((current) => ({ ...current, [key]: value }));
  };
  return (
    <>
      <Group
        title={GROUP.operation}
        hint="Off means nothing new starts; running runs are still evaluated."
      >
        <CheckSetting
          label={LABEL.operation.dispatcherOn}
          checked={form.enabled}
          onChange={(value) => {
            set('enabled', value);
          }}
        />
        <NumberSetting
          label={LABEL.operation.parallelTicketsWip}
          hint="At most this many tickets are worked on at the same time."
          value={form.wip}
          error={errors['wip']}
          onChange={(value) => {
            set('wip', value);
          }}
        />
        <TextSetting
          label={LABEL.operation.windowFromHhMm}
          hint="New runs start only inside the window, in local time. A window that ends before it begins wraps past midnight."
          short
          placeholder="18:00"
          value={form.from}
          error={errors['window']}
          onChange={(value) => {
            set('from', value);
          }}
        />
        <TextSetting
          label={LABEL.operation.windowToHhMm}
          short
          placeholder="07:00"
          value={form.to}
          onChange={(value) => {
            set('to', value);
          }}
        />
        <TextSetting
          label={LABEL.operation.onlyTicketsWithLabel}
          placeholder="empty means all ready tickets"
          choices={labels}
          value={form.optInLabel}
          onChange={(value) => {
            set('optInLabel', value);
          }}
        />
        <TextSetting
          label={LABEL.operation.neverTicketsWithLabel}
          choices={labels}
          value={form.optOutLabel}
          onChange={(value) => {
            set('optOutLabel', value);
          }}
        />
        <NumberSetting
          label={LABEL.operation.attemptsPerTicket}
          hint="After this many aborted runs a ticket is blocked."
          value={form.maxAttempts}
          error={errors['maxAttempts']}
          onChange={(value) => {
            set('maxAttempts', value);
          }}
        />
        <NumberSetting
          label={LABEL.operation.pauseAfterAUsageLimitMinutes}
          value={form.pauseMinutesOnLimit}
          error={errors['pauseMinutesOnLimit']}
          onChange={(value) => {
            set('pauseMinutesOnLimit', value);
          }}
        />
      </Group>
      <Group
        title={GROUP.autopilot}
        hint="Tickets run without approvals; research answers questions."
      >
        <CheckSetting
          label={LABEL.autopilot.autopilotOn}
          checked={form.autopilotEnabled}
          onChange={(value) => {
            set('autopilotEnabled', value);
          }}
        />
        <TextSetting
          label={LABEL.autopilot.autopilotExceptionLabel}
          placeholder="empty means no exception"
          choices={labels}
          value={form.autopilotExceptLabel}
          onChange={(value) => {
            set('autopilotExceptLabel', value);
          }}
        />
        <NumberSetting
          label={LABEL.autopilot.mergeSessionsPerConflict1To5}
          value={form.autopilotMaxMergeSessions}
          error={errors['autopilot.maxMergeSessions']}
          onChange={(value) => {
            set('autopilotMaxMergeSessions', value);
          }}
        />
      </Group>
      <Group title={GROUP.merging}>
        <SelectSetting
          label={LABEL.merging.mergeStrategy}
          value={form.mergeStrategy}
          options={[
            { value: 'merge', label: 'Merge commit (all commits stay)' },
            { value: 'squash', label: 'Squash (one commit per ticket)' },
          ]}
          onChange={(value) => {
            set('mergeStrategy', value === 'squash' ? 'squash' : 'merge');
          }}
        />
        <CheckSetting
          label={LABEL.merging.waitForApprovalBeforeMerging}
          hint={
            form.autopilotEnabled
              ? 'The autopilot takes precedence for tickets it runs.'
              : 'Finished tickets wait until you accept them.'
          }
          checked={form.reviewBeforeMerge}
          onChange={(value) => {
            set('reviewBeforeMerge', value);
          }}
        />
        <SelectSetting
          label={LABEL.merging.worktrees}
          hint="Joining needs the same spec and target branch and paths that do not overlap."
          value={form.joinWorktrees}
          options={[
            { value: 'none', label: 'One worktree per ticket' },
            { value: 'same-spec', label: 'Tickets of one spec share a worktree' },
          ]}
          onChange={(value) => {
            set('joinWorktrees', value === 'same-spec' ? 'same-spec' : 'none');
          }}
        />
      </Group>
    </>
  );
}

function WorktreeSetup({ form, errors, edit }: FormProps) {
  return (
    <Group
      title={GROUP.worktreeSetup}
      hint="Commands run in a fresh worktree before Claude starts, one after the other. The folder is relative to the worktree root."
    >
      <SetupStepsEditor form={form} errors={errors} edit={edit} />
      <NumberSetting
        label={LABEL.worktreeSetup.setupTimeoutMinutes}
        hint="The whole setup is stopped after this long."
        value={form.worktreeSetupTimeoutMinutes}
        error={errors['worktreeSetupTimeoutMinutes']}
        onChange={(value) => {
          edit((current) => ({ ...current, worktreeSetupTimeoutMinutes: value }));
        }}
      />
    </Group>
  );
}

function Checks({ form, errors, edit }: FormProps) {
  return (
    <Group
      title={GROUP.checks}
      hint="Build, tests and linters run in the worktree after a work run, before the review. A failed required check sends the ticket back to the agent with the end of its output and counts as an attempt; a failed advisory check is shown to the reviewer."
    >
      <ChecksEditor form={form} errors={errors} edit={edit} />
    </Group>
  );
}

const LEVEL_KEYS = ['light', 'medium', 'strong'] as const;

function Profiles({
  form,
  errors,
  accounts,
  edit,
  base,
}: FormProps & { base: DispatcherConfigView }) {
  const names = profileNames(form);
  const set = <K extends keyof DispatcherForm>(key: K, value: DispatcherForm[K]) => {
    edit((current) => ({ ...current, [key]: value }));
  };
  return (
    <>
      <Group
        title={GROUP.profiles}
        hint="Model, effort and limits of a run, from cheap to expensive. Empty fields use the defaults of the agent."
      >
        <ProfilesEditor
          form={form}
          errors={errors}
          accounts={accounts}
          edit={edit}
          defaults={base.config}
        />
        <SelectSetting
          label={LABEL.profiles.defaultProfile}
          hint="Used when no rule and no label picks one."
          value={form.defaultProfile}
          error={errors['defaultProfile']}
          options={profileOptions(names, form.defaultProfile, '-')}
          onChange={(value) => {
            set('defaultProfile', value);
          }}
        />
        <CheckSetting
          label={LABEL.profiles.escalateAfterAnAbort}
          hint="Each further attempt uses the next profile of the ladder."
          checked={form.escalate}
          onChange={(value) => {
            set('escalate', value);
          }}
        />
        <CheckSetting
          label={LABEL.profiles.allowFable}
          hint="Profiles may use the Fable model."
          checked={form.allowFable}
          onChange={(value) => {
            set('allowFable', value);
          }}
        />
      </Group>
      <Group
        title={GROUP.levels}
        hint="The profile a ticket builds with once its estimate is confirmed. A level without a profile falls through to the next rule."
      >
        {LEVEL_KEYS.map((level) => (
          <SelectSetting
            key={level}
            label={LABEL.levels[level]}
            value={form.levels[level]}
            error={errors[`levels.${level}`]}
            options={profileOptions(names, form.levels[level], 'No profile')}
            onChange={(value) => {
              edit((current) => ({ ...current, levels: { ...current.levels, [level]: value } }));
            }}
          />
        ))}
      </Group>
      <Group
        title={GROUP.escalationLadder}
        hint="Profiles from cheap to expensive, used when escalation is on."
      >
        <LadderEditor form={form} errors={errors} edit={edit} />
      </Group>
      <Group
        title={GROUP.rules}
        hint="The first matching rule picks the profile. All set conditions of a rule must hold."
      >
        <RulesEditor form={form} errors={errors} accounts={accounts} edit={edit} />
      </Group>
    </>
  );
}

function AccountSettings({ form, errors, edit }: FormProps) {
  const set = <K extends keyof DispatcherForm>(key: K, value: DispatcherForm[K]) => {
    edit((current) => ({ ...current, [key]: value }));
  };
  return (
    <Group
      title={GROUP.accounts}
      hint="How an account is picked among the allowed ones of a profile."
    >
      <SelectSetting
        label={LABEL.accounts.accountChoice}
        value={form.accountStrategy}
        options={[
          { value: 'most-free', label: 'Most free capacity' },
          { value: 'order', label: 'First free one of the list' },
        ]}
        onChange={(value) => {
          set('accountStrategy', value === 'order' ? 'order' : 'most-free');
        }}
      />
      <NumberSetting
        label={LABEL.accounts.accountFullFromPercent}
        value={form.accountLimitPercent}
        error={errors['accountLimitPercent']}
        onChange={(value) => {
          set('accountLimitPercent', value);
        }}
      />
      <NumberSetting
        label={LABEL.accounts.reserveFor5HoursPercentPoints}
        value={form.accountReserveFiveHour}
        error={errors['accountReserveFiveHour']}
        onChange={(value) => {
          set('accountReserveFiveHour', value);
        }}
      />
      <NumberSetting
        label={LABEL.accounts.reserveForTheWeekPercentPoints}
        value={form.accountReserveWeek}
        error={errors['accountReserveWeek']}
        onChange={(value) => {
          set('accountReserveWeek', value);
        }}
      />
      <NumberSetting
        label={LABEL.accounts.noReserveWhen5HoursResetWithinMinutes}
        value={form.accountResetGraceMinutes}
        error={errors['accountResetGraceMinutes']}
        onChange={(value) => {
          set('accountResetGraceMinutes', value);
        }}
      />
    </Group>
  );
}

function AutoRuns({ form, errors, edit }: FormProps) {
  const names = profileNames(form);
  const models = useModelChoices(form.estimatorAgent);
  const catalog = useCodexModels();
  const runsOn = form.estimatorModel.trim() === '' ? form.codexModel : form.estimatorModel;
  const set = <K extends keyof DispatcherForm>(key: K, value: DispatcherForm[K]) => {
    edit((current) => ({ ...current, [key]: value }));
  };
  return (
    <>
      <Group
        title={GROUP.research}
        hint="Open questions are researched by a read-only Claude session."
      >
        <CheckSetting
          label={LABEL.research.researchNewQuestionsAutomatically}
          checked={form.researchAuto}
          onChange={(value) => {
            set('researchAuto', value);
          }}
        />
        <NumberSetting
          label={LABEL.research.parallelResearchRuns1To5}
          value={form.researchWip}
          error={errors['research.wip']}
          onChange={(value) => {
            set('researchWip', value);
          }}
        />
        <NumberSetting
          label={LABEL.research.automaticResearchRunsPerDay}
          value={form.researchMaxPerDay}
          error={errors['research.maxPerDay']}
          onChange={(value) => {
            set('researchMaxPerDay', value);
          }}
        />
        <SelectSetting
          label={LABEL.research.researchProfile}
          value={form.researchProfile}
          error={errors['research.profile']}
          options={profileOptions(names, form.researchProfile, 'Default profile')}
          onChange={(value) => {
            set('researchProfile', value);
          }}
        />
      </Group>
      <Group
        title={GROUP.planning}
        hint="Tickets are planned by a read-only Claude session; the plan lands on the ticket."
      >
        <CheckSetting
          label={LABEL.planning.planOnlyAutoTicketsThatNeedItAutomatically}
          checked={form.planningAuto}
          onChange={(value) => {
            set('planningAuto', value);
          }}
        />
        <NumberSetting
          label={LABEL.planning.parallelPlanningRuns1To5}
          value={form.planningWip}
          error={errors['planning.wip']}
          onChange={(value) => {
            set('planningWip', value);
          }}
        />
        <CheckSetting
          label={LABEL.planning.fillInTheAcceptanceWhilePlanning}
          checked={form.planningAcceptance}
          onChange={(value) => {
            set('planningAcceptance', value);
          }}
        />
        <SelectSetting
          label={LABEL.planning.planningProfile}
          value={form.planningProfile}
          error={errors['planning.profile']}
          options={profileOptions(names, form.planningProfile, 'Default profile')}
          onChange={(value) => {
            set('planningProfile', value);
          }}
        />
      </Group>
      <Group
        title={GROUP.estimator}
        hint="A cheap model run estimates the minutes and the level of a planned ticket before its build."
      >
        <CheckSetting
          label={LABEL.estimator.estimateBeforeTheBuild}
          checked={form.estimatorEnabled}
          onChange={(value) => {
            set('estimatorEnabled', value);
          }}
        />
        <SelectSetting
          label={LABEL.estimator.estimatorAgent}
          value={form.estimatorAgent}
          error={errors['estimator.agent']}
          options={[
            { value: 'claude', label: 'Claude' },
            { value: 'codex', label: 'Codex' },
          ]}
          onChange={(value) => {
            const agent = value === 'codex' ? 'codex' : 'claude';
            if (agent === form.estimatorAgent) return;
            // the model names of one agent mean nothing to the other, as in the profile dialog
            edit((current) => ({ ...current, estimatorAgent: agent, estimatorModel: '' }));
          }}
        />
        <TextSetting
          label={LABEL.estimator.estimatorModel}
          choices={models}
          marksNew={false}
          placeholder={form.estimatorAgent === 'codex' ? 'Codex setting' : 'CLI default'}
          hint={
            unlistedModel(form.estimatorAgent, form.estimatorModel, catalog)
              ? UNLISTED_MODEL
              : undefined
          }
          value={form.estimatorModel}
          error={errors['estimator.model']}
          onChange={(value) => {
            set('estimatorModel', value);
          }}
        />
        <SelectSetting
          label={LABEL.estimator.estimatorEffort}
          value={form.estimatorEffort}
          error={errors['estimator.effort']}
          options={effortOptions(
            form.estimatorAgent,
            runsOn,
            catalog,
            form.estimatorEffort,
            form.codexEffort,
          )}
          onChange={(value) => {
            set('estimatorEffort', value);
          }}
        />
        <NumberSetting
          label={LABEL.estimator.estimateTimeoutMinutes}
          value={form.estimatorTimeoutMinutes}
          error={errors['estimator.timeoutMinutes']}
          onChange={(value) => {
            set('estimatorTimeoutMinutes', value);
          }}
        />
        <NumberSetting
          label={LABEL.estimator.parallelEstimates1To5}
          value={form.estimatorWip}
          error={errors['estimator.wip']}
          onChange={(value) => {
            set('estimatorWip', value);
          }}
        />
        <NumberSetting
          label={LABEL.estimator.budgetBufferPercent}
          hint="The budget of a run is the estimate times this share, 100 to 400."
          value={form.estimatorBufferPercent}
          error={errors['estimator.bufferPercent']}
          onChange={(value) => {
            set('estimatorBufferPercent', value);
          }}
        />
        <NumberSetting
          label={LABEL.estimator.similarTicketsNeeded}
          hint="Finished tickets of the project and level that the budget blends with the estimate."
          value={form.estimatorSimilarMin}
          error={errors['estimator.similarMin']}
          onChange={(value) => {
            set('estimatorSimilarMin', value);
          }}
        />
      </Group>
    </>
  );
}

function ClaudeSettings({ form, errors, edit }: FormProps) {
  const modes = useKnownChoices('permissionModes');
  const tools = useKnownChoices('tools');
  const set = <K extends keyof DispatcherForm>(key: K, value: DispatcherForm[K]) => {
    edit((current) => ({ ...current, [key]: value }));
  };
  return (
    <Group title={GROUP.claude} hint="How the dispatcher calls Claude Code.">
      <TextSetting
        label={LABEL.claude.claudeCommand}
        hint="claude or a full path."
        mono
        value={form.command}
        error={errors['claude.command']}
        onChange={(value) => {
          set('command', value);
        }}
      />
      <TextSetting
        label={LABEL.claude.permissionMode}
        hint="Value of --permission-mode."
        choices={modes}
        value={form.permissionMode}
        error={errors['claude.permissionMode']}
        onChange={(value) => {
          set('permissionMode', value);
        }}
      />
      <TextSetting
        label={LABEL.claude.gitBashPathWindowsOnly}
        hint="Empty means the dispatcher looks for it."
        mono
        value={form.gitBashPath}
        error={errors['claude.gitBashPath']}
        onChange={(value) => {
          set('gitBashPath', value);
        }}
      />
      <AreaSetting
        label={LABEL.claude.allowedToolsOnePerLine}
        hint="What the agent may do without asking (--allowedTools)."
        rows={6}
        adder={{ label: 'Add a tool', choices: tools }}
        value={form.allowedTools}
        error={errors['claude.allowedTools'] ?? errors['claude.extraArgs']}
        onChange={(value) => {
          set('allowedTools', value);
        }}
      />
      <AreaSetting
        label={LABEL.claude.extraTextForEveryPrompt}
        rows={3}
        value={form.promptExtra}
        onChange={(value) => {
          set('promptExtra', value);
        }}
      />
    </Group>
  );
}

function CodexSettings({ form, errors, edit }: FormProps) {
  const models = useModelChoices('codex');
  const catalog = useCodexModels();
  const modelHint = 'default, or a model name. Profiles can name their own.';
  const set = <K extends keyof DispatcherForm>(key: K, value: DispatcherForm[K]) => {
    edit((current) => ({ ...current, [key]: value }));
  };
  return (
    <Group title={GROUP.codex} hint="How the dispatcher calls Codex.">
      <TextSetting
        label={LABEL.codex.codexCommand}
        hint="codex or a full path."
        mono
        value={form.codexCommand}
        error={errors['codex.command']}
        onChange={(value) => {
          set('codexCommand', value);
        }}
      />
      <TextSetting
        label={LABEL.codex.codexModel}
        hint={
          unlistedModel('codex', form.codexModel, catalog)
            ? `${modelHint} ${UNLISTED_MODEL}`
            : modelHint
        }
        mono
        choices={models}
        marksNew={false}
        value={form.codexModel}
        error={errors['codex.model']}
        onChange={(value) => {
          set('codexModel', value);
        }}
      />
      <SelectSetting
        label={LABEL.codex.codexEffort}
        value={form.codexEffort}
        error={errors['codex.effort']}
        options={effortOptions('codex', form.codexModel, catalog, form.codexEffort)}
        onChange={(value) => {
          set('codexEffort', value);
        }}
      />
      <AreaSetting
        label={LABEL.codex.extraArgumentsOnePerLine}
        hint="Added to every codex exec call."
        rows={3}
        value={form.codexExtraArgs}
        error={errors['codex.extraArgs']}
        onChange={(value) => {
          set('codexExtraArgs', value);
        }}
      />
    </Group>
  );
}

function ConfigEditor({
  view,
  accounts,
}: {
  view: DispatcherConfigView;
  accounts: AccountChoice[];
}) {
  const [base, setBase] = useState(view);
  const pristine = useMemo(() => toForm(base.config), [base]);
  const [form, setForm] = useState(pristine);
  const [submitted, setSubmitted] = useState(false);
  const [saved, setSaved] = useState(false);
  const save = useSaveDispatcherConfig();
  const dirty = JSON.stringify(form) !== JSON.stringify(pristine);
  useUnsavedChanges(dirty);
  const page = useDispatcherPage();
  const { openSub } = useSection();
  const formRef = useRef<HTMLFormElement>(null);
  const problemWanted = useRef(false);

  // a version from elsewhere replaces the form only while nothing is being edited
  if (view !== base && !dirty) {
    setBase(view);
    setForm(toForm(view.config));
  }
  const behind = view.version !== base.version;
  const errors: FieldErrors = {
    ...(submitted ? checkForm(form) : {}),
    ...serverErrors(save.error),
  };

  const edit: Edit = (update) => {
    setForm(update);
    setSaved(false);
    if (save.isError) save.reset();
  };

  function reload() {
    setBase(view);
    setForm(toForm(view.config));
    setSaved(false);
    save.reset();
  }

  // moves to the first page with a problem when the shown one has none; the effect focuses it
  function showProblems(found: FieldErrors) {
    const fields = Object.keys(found);
    problemWanted.current = true;
    const first = firstPageOf(fields);
    if (first && !fields.some((field) => pageOfField(field) === page.id)) openSub(first);
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    setSubmitted(true);
    const found = checkForm(form);
    if (Object.keys(found).length > 0) {
      showProblems(found);
      return;
    }
    save.mutate(
      { version: base.version, config: toConfig(form, base.config) },
      {
        onError: (error) => {
          showProblems(serverErrors(error));
        },
        onSuccess: (next) => {
          setBase(next);
          setForm(toForm(next.config));
          setSubmitted(false);
          setSaved(true);
        },
      },
    );
  }

  const flagged = [...new Set(Object.keys(errors).map(pageOfField))];
  useFlaggedSubs(flagged);
  const problemKey = Object.keys(errors).join(' ');
  useEffect(() => {
    if (!problemWanted.current) return;
    const target = firstProblem(formRef.current);
    if (!target) return;
    problemWanted.current = false;
    target.focus();
  }, [page.id, problemKey]);
  let status: SaveState = 'idle';
  if (save.isPending) status = 'saving';
  else if (save.isError) status = 'error';
  else if (dirty) status = 'dirty';
  else if (saved) status = 'saved';

  const props: FormProps = { form, errors, accounts, edit };
  return (
    <form
      ref={formRef}
      className="dispatcher-form"
      aria-label={FORM_LABEL}
      onSubmit={submit}
      noValidate
    >
      {behind && page.form && (
        <p className="form-error" role="alert">
          The configuration was changed elsewhere.{' '}
          <Button type="button" onClick={reload}>
            Reload
          </Button>
        </p>
      )}
      <Operation {...props} />
      <WorktreeSetup {...props} />
      <Checks {...props} />
      <Profiles {...props} base={base} />
      <AccountSettings {...props} />
      <AutoRuns {...props} />
      <ClaudeSettings {...props} />
      <CodexSettings {...props} />
      {page.form && (
        <>
          <FormError
            message={problemMessage(save.error, MESSAGES, 'Could not save the configuration.')}
          />
          <div className={dirty || save.isPending ? 'settings-footer' : 'settings-footer idle'}>
            <Button type="submit" variant="primary" disabled={save.isPending || !dirty}>
              Save dispatcher settings
            </Button>
          </div>
          <SaveStatus state={status} />
        </>
      )}
    </form>
  );
}

export function DispatcherSection() {
  const { headingId } = useSection();
  const page = useDispatcherPage();
  const config = useQuery(dispatcherConfigQuery());
  const accounts = useQuery(accountsQuery());
  const choices: AccountChoice[] = (accounts.data?.items ?? []).map((account) => ({
    slug: account.slug,
    name: account.name,
    enabled: account.enabled,
    kind: account.kind,
  }));
  return (
    <Panel
      as="section"
      className="panel page-section settings-card"
      aria-labelledby={headingId}
      aria-label={headingId ? undefined : 'Dispatcher'}
    >
      {config.status === 'pending' && <p className="muted">Loading the dispatcher settings...</p>}
      {config.status === 'error' && (
        <p className="form-error">Could not load the dispatcher settings.</p>
      )}
      {config.status === 'success' && <ConfigEditor view={config.data} accounts={choices} />}
      {config.status === 'success' && (
        <Group title={GROUP.confirmation} hint="This switch is saved when you change it.">
          <StepUpPanel />
        </Group>
      )}
      {config.status === 'success' && (
        <PromptsEditor hidden={pageOfGroup(GROUP.prompts) !== page.id} />
      )}
    </Panel>
  );
}
