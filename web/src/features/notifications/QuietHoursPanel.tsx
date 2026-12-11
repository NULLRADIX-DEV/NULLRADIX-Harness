import { useState } from 'react';
import { fieldErrors, hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { problemMessage } from '../../shared/api/problemMessage';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { Switch } from '../../shared/ui/Switch';
import { SettingRow } from '../settings/SettingRow';
import type { NotificationControls } from './controls';
import { NOTIFICATION_TEXT } from './labels';

type Edge = 'from' | 'to';

const TIME = /^([01]\d|2[0-3]):[0-5]\d$/;

const EDGE_FIELDS: Readonly<Record<Edge, string>> = {
  from: 'quietHours.from',
  to: 'quietHours.to',
};

interface TimeRowProps {
  label: string;
  hint: string;
  value: string;
  error: string | undefined;
  disabled: boolean;
  onCommit: (time: string) => void;
  // the person types again, so a refusal of the old time no longer applies
  onEdit: () => void;
}

// A time of day kept while it is edited and saved when the field is left or Enter is pressed.
function TimeRow({ label, hint, value, error, disabled, onCommit, onEdit }: TimeRowProps) {
  const [draft, setDraft] = useState(value);
  const [shown, setShown] = useState(value);
  // a saved value arriving from elsewhere, or a refused one put back, replaces the draft
  if (value !== shown) {
    setShown(value);
    setDraft(value);
  }
  // typing 23:15 passes 23:01, so nothing is saved before the person is done
  function commit() {
    if (TIME.test(draft) && draft !== value) onCommit(draft);
  }
  return (
    <SettingRow label={label} hint={hint} error={error}>
      {(control) => (
        <input
          {...control}
          type="time"
          className="short"
          disabled={disabled}
          value={draft}
          onChange={(event) => {
            setDraft(event.target.value);
            onEdit();
          }}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === 'Enter') commit();
          }}
        />
      )}
    </SettingRow>
  );
}

export function QuietHoursPanel({ controls }: { controls: NotificationControls }) {
  const { settings, ready, save, problemOf, forget } = controls;
  const quiet = settings.quietHours;
  const [equal, setEqual] = useState<Edge | null>(null);
  const problem = problemOf('quietHours');
  const served = fieldErrors(problem);
  const shown = (edge: Edge): string | undefined =>
    equal === edge ? 'The start and the end must be different times.' : served[EDGE_FIELDS[edge]];

  function commit(edge: Edge, time: string) {
    const other = edge === 'from' ? quiet.to : quiet.from;
    if (time === other) {
      forget('quietHours');
      setEqual(edge);
      return;
    }
    setEqual(null);
    save('quietHours', { quietHours: { [edge]: time } });
  }

  return (
    <Panel
      as="section"
      className="panel page-section settings-card"
      aria-labelledby="notifications-quiet-heading"
    >
      <h3 id="notifications-quiet-heading">{NOTIFICATION_TEXT.quietHours}</h3>
      {problem !== undefined && hasUnplacedProblem(problem, [EDGE_FIELDS.from, EDGE_FIELDS.to]) && (
        <FormError message={problemMessage(problem, {}, 'Could not save the quiet hours.')} />
      )}
      <SettingRow
        label={NOTIFICATION_TEXT.quietHours}
        hint="Applies to ntfy, Telegram and Discord."
      >
        {(control) => (
          <Switch
            {...control}
            disabled={!ready}
            checked={quiet.enabled}
            onChange={(enabled) => {
              save('quietHours', { quietHours: { enabled } });
            }}
          />
        )}
      </SettingRow>
      <TimeRow
        label={NOTIFICATION_TEXT.quietStart}
        hint="The time of the computer that runs NULLRADIX. Included."
        value={quiet.from}
        error={shown('from')}
        disabled={!ready || !quiet.enabled}
        onCommit={(time) => {
          commit('from', time);
        }}
        onEdit={() => {
          setEqual(null);
        }}
      />
      <TimeRow
        label={NOTIFICATION_TEXT.quietEnd}
        hint="The time of the computer that runs NULLRADIX. Left out; an earlier time than the start ends on the next day."
        value={quiet.to}
        error={shown('to')}
        disabled={!ready || !quiet.enabled}
        onCommit={(time) => {
          commit('to', time);
        }}
        onEdit={() => {
          setEqual(null);
        }}
      />
    </Panel>
  );
}
