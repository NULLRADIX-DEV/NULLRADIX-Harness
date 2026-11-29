import { useQuery } from '@tanstack/react-query';
import { GENERAL_LABEL } from './labels';
import { problemMessage } from '../../shared/api/problemMessage';
import { autostartQuery, useSetAutostart, type Autostart } from '../../shared/query/autostart';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { SettingRow } from './SettingRow';
import { useSectionLabel } from './sectionContext';

const MESSAGES = {
  'autostart-failed': 'The system refused the login entry; the daemon log says why.',
};

export function autostartHint(status: Autostart): string {
  if (!status.available) return 'This host cannot start NULLRADIX at login.';
  return status.enabled
    ? 'NULLRADIX starts when you log in.'
    : 'Off: NULLRADIX starts when you open it.';
}

export function AutostartSection() {
  const status = useQuery(autostartQuery());
  const set = useSetAutostart();
  const data = status.data;
  const label = useSectionLabel('General');
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      {status.isError && <FormError message="Could not load the login setting." />}
      <SettingRow
        label={GENERAL_LABEL.autostart}
        hint={data ? autostartHint(data) : undefined}
        error={problemMessage(set.error, MESSAGES, 'Could not change the setting.')}
      >
        {(control) => (
          <input
            {...control}
            type="checkbox"
            role="switch"
            disabled={!data?.available || set.isPending}
            checked={data?.enabled ?? false}
            onChange={(event) => {
              set.mutate(event.target.checked);
            }}
          />
        )}
      </SettingRow>
    </Panel>
  );
}
