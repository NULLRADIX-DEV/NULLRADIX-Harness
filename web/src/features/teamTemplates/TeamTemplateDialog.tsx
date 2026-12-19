import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { ApiProblemError, isVersionConflict } from '../../shared/api/errors';
import { fieldErrors, hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { Select, type SelectOption } from '../../shared/ui/Select';
import { Switch } from '../../shared/ui/Switch';
import { dispatcherConfigQuery } from '../dispatcher/queries';
import { FormDialog } from '../settings/FormDialog';
import {
  canAddBuilder,
  canAddReviewer,
  check,
  createOf,
  draftOf,
  fingerprint,
  FOCUS_LABEL,
  newBuilder,
  newReviewer,
  orderedSeats,
  patchOf,
  repairs,
  seatLabel,
  type Draft,
  type Focus,
  type SeatDraft,
  type SeatProblems,
} from './draft';
import {
  CONFLICT_MESSAGE,
  GONE_MESSAGE,
  NAME_MAX,
  OWN_PROFILE,
  PROBLEM_TEXT,
  TEAM_FIELD,
  TEAM_TEXT,
} from './labels';
import {
  teamTemplatesQuery,
  useCreateTeamTemplate,
  useUpdateTeamTemplate,
  type Scope,
  type TeamTemplate,
} from './queries';
import './teamTemplates.css';

const ROUNDS: SelectOption[] = [1, 2, 3, 4, 5].map((rounds) => ({
  value: String(rounds),
  label: String(rounds),
}));

const FOCI: SelectOption[] = (Object.keys(FOCUS_LABEL) as Focus[]).map((focus) => ({
  value: focus,
  label: FOCUS_LABEL[focus],
}));

// The profiles to pick from; a profile no longer there stays visible so it never reads as another.
function profileOptions(names: readonly string[] | undefined, value: string): SelectOption[] {
  const missing = value !== '' && !(names ?? []).includes(value);
  return [
    { value: '', label: OWN_PROFILE },
    ...(missing ? [{ value, label: `(missing: ${value})` }] : []),
    ...(names ?? []).map((name) => ({ value: name, label: name })),
  ];
}

interface SeatProps {
  label: string;
  seat: SeatDraft;
  reviewer?: boolean;
  profiles: readonly string[] | undefined;
  problems: SeatProblems | undefined;
  // what the daemon refused about the seat
  refused: SeatProblems;
  onChange: (change: Partial<SeatDraft>) => void;
  onRemove?: () => void;
}

function Seat({
  label,
  seat,
  reviewer,
  profiles,
  problems,
  refused,
  onChange,
  onRemove,
}: SeatProps) {
  const errorId = useId();
  const profileProblem = problems?.profile ?? refused.profile;
  const promptProblem = problems?.prompt ?? refused.prompt;
  return (
    <fieldset className="team-seat">
      <legend>{label}</legend>
      <div className="team-seat-head">
        <label className="field">
          <span aria-hidden="true">{TEAM_FIELD.profile}</span>
          <Select
            aria-label={`${label} profile`}
            value={seat.profile}
            options={profileOptions(profiles, seat.profile)}
            {...(profileProblem === undefined
              ? {}
              : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-profile` })}
            onChange={(profile) => {
              onChange({ profile });
            }}
          />
        </label>
        {reviewer === true && (
          <label className="field">
            <span aria-hidden="true">{TEAM_FIELD.focus}</span>
            <Select
              aria-label={`${label} focus`}
              value={seat.focus}
              options={FOCI}
              onChange={(focus) => {
                onChange({ focus: focus as Focus });
              }}
            />
          </label>
        )}
        {onRemove && (
          <span className="team-seat-remove">
            <IconButton
              icon="remove"
              variant="ghost"
              label={`Remove ${label.toLowerCase()}`}
              onClick={onRemove}
            />
          </span>
        )}
      </div>
      <FieldError id={`${errorId}-profile`} message={profileProblem} />
      <label className="field">
        <span aria-hidden="true">{TEAM_FIELD.prompt}</span>
        <textarea
          aria-label={`${label} prompt`}
          rows={3}
          value={seat.prompt}
          placeholder="Empty uses the built-in prompt"
          {...(promptProblem === undefined
            ? {}
            : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-prompt` })}
          onChange={(event) => {
            onChange({ prompt: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-prompt`} message={promptProblem} />
    </fieldset>
  );
}

// The form of a team template; `original` is none for a new one.
export function TeamTemplateDialog({
  scope,
  original,
  taken,
  onClose,
}: {
  scope: Scope;
  original: TeamTemplate | null;
  taken: readonly string[];
  onClose: () => void;
}) {
  const [base, setBase] = useState(original);
  const [draft, setDraft] = useState(() => draftOf(original));
  // the version the last save was based on, which a newer one answers
  const [sentVersion, setSentVersion] = useState<number | null>(null);
  const create = useCreateTeamTemplate();
  const update = useUpdateTeamTemplate();
  const list = useQuery(teamTemplatesQuery(scope));
  const config = useQuery(dispatcherConfigQuery());
  const profiles = config.data?.config.profiles.map((profile) => profile.name.trim());
  const nameId = useId();
  const errorId = useId();

  const latest =
    original === null ? null : (list.data?.find((each) => each.id === original.id) ?? null);
  const gone = original !== null && list.data !== undefined && latest === null;
  const pending = create.isPending || update.isPending;
  const error: unknown = create.error ?? update.error;
  const problems = check(draft, taken, profiles);
  const changed = fingerprint(draft) !== fingerprint(draftOf(base));
  // a template with a deleted profile is saved again once the profile is back
  const savable = changed || (base !== null && repairs(base));
  const fixedDefault = original?.isDefault === true && scope === null;

  const sent = fieldErrors(error);
  const code = error instanceof ApiProblemError ? error.code : null;
  const nameTaken =
    code === 'team-template-name-taken' ? PROBLEM_TEXT['team-template-name-taken'] : undefined;
  const seatRefusal = (key: number): SeatProblems => {
    const at = String(orderedSeats(draft).findIndex((each) => each.key === key));
    const profile = sent[`members[${at}].profile`];
    const prompt = sent[`members[${at}].prompt`];
    return {
      ...(profile === undefined ? {} : { profile }),
      ...(prompt === undefined ? {} : { prompt }),
    };
  };
  const placed = [
    'name',
    'maxRounds',
    'budgetCents',
    'budgetTokens',
    ...orderedSeats(draft).flatMap((_, at) => [
      `members[${String(at)}].profile`,
      `members[${String(at)}].prompt`,
    ]),
  ];
  const nameProblem = problems.name ?? sent['name'] ?? nameTaken;

  // an answer of the daemon belongs to what was sent, so an edit takes it back
  function touch() {
    // a running save keeps its observer, so only a shown error is cleared
    if (pending || isVersionConflict(error) || (!create.isError && !update.isError)) return;
    create.reset();
    update.reset();
  }

  function edit(change: Partial<Draft>) {
    touch();
    setDraft((previous) => ({ ...previous, ...change }));
  }

  function editSeat(key: number, change: Partial<SeatDraft>) {
    touch();
    setDraft((previous) => {
      const apply = (each: SeatDraft) => (each.key === key ? { ...each, ...change } : each);
      return {
        ...previous,
        orchestrator: apply(previous.orchestrator),
        builders: previous.builders.map(apply),
        reviewers: previous.reviewers.map(apply),
      };
    });
  }

  function submit(version: number) {
    if (original === null) {
      create.mutate(createOf(draft, scope), { onSuccess: onClose });
      return;
    }
    if (base === null) return;
    setSentVersion(version);
    update.mutate({ id: original.id, body: patchOf(base, draft, version) }, { onSuccess: onClose });
  }

  const title = original === null ? TEAM_TEXT.newTemplate : `Edit ${original.name}`;
  return (
    <FormDialog
      title={title}
      submitLabel={original === null ? 'Add template' : 'Save'}
      wide
      ready={draft.name.trim() !== '' && problems.count === 0 && savable && !gone && !pending}
      pending={pending}
      dirty={changed}
      onSubmit={() => {
        submit(base?.version ?? 0);
      }}
      onClose={onClose}
    >
      <label className="field">
        <span id={nameId}>{TEAM_FIELD.name}</span>
        <input
          aria-labelledby={nameId}
          value={draft.name}
          autoComplete="off"
          maxLength={NAME_MAX * 2}
          autoFocus
          {...(nameProblem === undefined
            ? {}
            : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-name` })}
          onChange={(event) => {
            edit({ name: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-name`} message={nameProblem} />
      <label className="team-switch">
        <Switch
          checked={draft.isDefault}
          disabled={fixedDefault}
          onChange={(isDefault) => {
            edit({ isDefault });
          }}
        />
        <span>{TEAM_FIELD.isDefault}</span>
      </label>
      {fixedDefault && (
        <p className="muted field-hint">Make another template the default to change this one.</p>
      )}
      <div className="team-limits">
        <label className="field">
          <span>{TEAM_FIELD.maxRounds}</span>
          <Select
            aria-label={TEAM_FIELD.maxRounds}
            {...(sent['maxRounds'] === undefined
              ? {}
              : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-rounds` })}
            value={draft.maxRounds}
            options={ROUNDS}
            onChange={(maxRounds) => {
              edit({ maxRounds });
            }}
          />
        </label>
        <div>
          <label className="field">
            <span>{TEAM_FIELD.budgetUsd}</span>
            <input
              aria-label={TEAM_FIELD.budgetUsd}
              inputMode="decimal"
              value={draft.budgetUsd}
              placeholder="None"
              autoComplete="off"
              {...((problems.budgetUsd ?? sent['budgetCents']) === undefined
                ? {}
                : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-cents` })}
              onChange={(event) => {
                edit({ budgetUsd: event.target.value });
              }}
            />
          </label>
          <FieldError id={`${errorId}-cents`} message={problems.budgetUsd ?? sent['budgetCents']} />
        </div>
        <div>
          <label className="field">
            <span>{TEAM_FIELD.budgetTokens}</span>
            <input
              aria-label={TEAM_FIELD.budgetTokens}
              inputMode="numeric"
              value={draft.budgetTokens}
              placeholder="None"
              autoComplete="off"
              {...((problems.budgetTokens ?? sent['budgetTokens']) === undefined
                ? {}
                : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-tokens` })}
              onChange={(event) => {
                edit({ budgetTokens: event.target.value });
              }}
            />
          </label>
          <FieldError
            id={`${errorId}-tokens`}
            message={problems.budgetTokens ?? sent['budgetTokens']}
          />
        </div>
      </div>
      <FieldError id={`${errorId}-rounds`} message={sent['maxRounds']} />
      <Seat
        label={TEAM_FIELD.orchestrator}
        seat={draft.orchestrator}
        profiles={profiles}
        problems={problems.seats.get(draft.orchestrator.key)}
        refused={seatRefusal(draft.orchestrator.key)}
        onChange={(change) => {
          editSeat(draft.orchestrator.key, change);
        }}
      />
      <fieldset className="team-group">
        <legend>{TEAM_FIELD.builders}</legend>
        {draft.builders.map((seat, index) => (
          <Seat
            key={seat.key}
            label={seatLabel('Builder', index)}
            seat={seat}
            profiles={profiles}
            problems={problems.seats.get(seat.key)}
            refused={seatRefusal(seat.key)}
            onChange={(change) => {
              editSeat(seat.key, change);
            }}
            {...(draft.builders.length > 1 && {
              onRemove: () => {
                edit({ builders: draft.builders.filter((each) => each.key !== seat.key) });
              },
            })}
          />
        ))}
        <div>
          <Button
            type="button"
            className="small"
            disabled={!canAddBuilder(draft)}
            onClick={() => {
              edit({ builders: [...draft.builders, newBuilder()] });
            }}
          >
            {TEAM_FIELD.addBuilder}
          </Button>
        </div>
      </fieldset>
      <fieldset className="team-group">
        <legend>{TEAM_FIELD.reviewers}</legend>
        {draft.reviewers.map((seat, index) => (
          <Seat
            key={seat.key}
            label={seatLabel('Reviewer', index)}
            seat={seat}
            reviewer
            profiles={profiles}
            problems={problems.seats.get(seat.key)}
            refused={seatRefusal(seat.key)}
            onChange={(change) => {
              editSeat(seat.key, change);
            }}
            onRemove={() => {
              edit({ reviewers: draft.reviewers.filter((each) => each.key !== seat.key) });
            }}
          />
        ))}
        <div>
          <Button
            type="button"
            className="small"
            disabled={!canAddReviewer(draft)}
            onClick={() => {
              edit({ reviewers: [...draft.reviewers, newReviewer(draft.reviewers)] });
            }}
          >
            {TEAM_FIELD.addReviewer}
          </Button>
        </div>
      </fieldset>
      {config.isError && (
        <FormError message="Could not load the profiles. Only the ticket's own profile can be picked." />
      )}
      {gone && <FormError message={GONE_MESSAGE} />}
      {isVersionConflict(error) ? (
        <ConflictChoice
          label="Save conflict"
          message={CONFLICT_MESSAGE}
          reloadLabel="Load current"
          busy={pending}
          loaded={latest !== null && latest.version !== sentVersion}
          autoFocus
          onReload={() => {
            update.reset();
            if (latest !== null) {
              setBase(latest);
              setDraft(draftOf(latest));
            }
          }}
          onKeep={() => {
            if (latest !== null) submit(latest.version);
          }}
        />
      ) : (
        <FormError
          message={
            nameTaken === undefined && hasUnplacedProblem(error, placed)
              ? problemMessage(error, PROBLEM_TEXT, 'Could not save the template.')
              : null
          }
        />
      )}
    </FormDialog>
  );
}
