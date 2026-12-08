import { FONT_SCALES, FONT_SCALE_LABELS } from '../../shared/lib/fontScale';
import {
  DENSITIES,
  type Density,
  type InterfaceSettings,
} from '../../shared/lib/interfaceSettings';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { Segmented } from '../../shared/ui/Segmented';
import { Select } from '../../shared/ui/Select';
import { Switch } from '../../shared/ui/Switch';
import { useInterfaceControls } from './interfaceControls';
import { INTERFACE_LABEL } from './labels';
import { SettingRow, labelIdOf } from './SettingRow';

type RailHover = InterfaceSettings['railHover'];

const DENSITY_LABELS: Readonly<Record<Density, string>> = {
  comfortable: 'Comfortable',
  compact: 'Compact',
};

const RAIL_HOVERS: readonly { value: RailHover; label: string }[] = [
  { value: 'liquid', label: 'Liquid' },
  { value: 'icons', label: 'Icons only' },
];

// Choices of the archive; a stored value outside them is shown too, so it never reads as another.
const ARCHIVE_DAYS = [0, 7, 14, 30];

export function archiveLabel(days: number): string {
  if (days === 0) return 'Never';
  return days === 1 ? 'After 1 day' : `After ${String(days)} days`;
}

export function archiveOptions(stored: number): { value: string; label: string }[] {
  const days = ARCHIVE_DAYS.includes(stored) ? ARCHIVE_DAYS : [...ARCHIVE_DAYS, stored];
  return [...days]
    .sort((a, b) => a - b)
    .map((value) => ({ value: String(value), label: archiveLabel(value) }));
}

export function InterfaceSection() {
  const { settings, ready, loadFailed, save, errorOf } = useInterfaceControls();
  return (
    <>
      {loadFailed && <FormError message="Could not load the interface settings." />}
      <Panel
        as="section"
        className="panel page-section settings-card"
        aria-labelledby="interface-look-heading"
      >
        <h3 id="interface-look-heading">Look</h3>
        <SettingRow
          label={INTERFACE_LABEL.density}
          hint="Compact cards fold their labels and show fewer badges."
          error={errorOf('density')}
        >
          {(control) => (
            <Segmented
              {...control}
              aria-labelledby={labelIdOf(control.id)}
              disabled={!ready}
              label={INTERFACE_LABEL.density}
              value={settings.density}
              options={DENSITIES.map((value) => ({ value, label: DENSITY_LABELS[value] }))}
              onChange={(density) => {
                save({ density });
              }}
            />
          )}
        </SettingRow>
        <SettingRow
          label={INTERFACE_LABEL.fontScale}
          hint="The size of the text in the whole app."
          error={errorOf('fontScale')}
        >
          {(control) => (
            <Segmented
              {...control}
              aria-labelledby={labelIdOf(control.id)}
              disabled={!ready}
              label={INTERFACE_LABEL.fontScale}
              value={settings.fontScale}
              options={FONT_SCALES.map((value) => ({ value, label: FONT_SCALE_LABELS[value] }))}
              onChange={(fontScale) => {
                save({ fontScale });
              }}
            />
          )}
        </SettingRow>
      </Panel>
      <Panel
        as="section"
        className="panel page-section settings-card"
        aria-labelledby="interface-board-heading"
      >
        <h3 id="interface-board-heading">Board</h3>
        <SettingRow
          label={INTERFACE_LABEL.hideNotNeeded}
          hint="The tickets stay; only the column is left out of the board."
          error={errorOf('hideNotNeeded')}
        >
          {(control) => (
            <Switch
              {...control}
              disabled={!ready}
              checked={settings.hideNotNeeded}
              onChange={(hideNotNeeded) => {
                save({ hideNotNeeded });
              }}
            />
          )}
        </SettingRow>
        <SettingRow
          label={INTERFACE_LABEL.hideInPlanning}
          hint="The tickets stay; only the column is left out of the board."
          error={errorOf('hideInPlanning')}
        >
          {(control) => (
            <Switch
              {...control}
              disabled={!ready}
              checked={settings.hideInPlanning}
              onChange={(hideInPlanning) => {
                save({ hideInPlanning });
              }}
            />
          )}
        </SettingRow>
        <SettingRow
          label={INTERFACE_LABEL.archive}
          hint="Done tickets leave the board after this long. Search still finds them."
          error={errorOf('doneArchiveDays')}
        >
          {(control) => (
            <Select
              {...control}
              aria-labelledby={labelIdOf(control.id)}
              disabled={!ready}
              value={String(settings.doneArchiveDays)}
              options={archiveOptions(settings.doneArchiveDays)}
              onChange={(days) => {
                save({ doneArchiveDays: Number(days) });
              }}
            />
          )}
        </SettingRow>
      </Panel>
      <Panel
        as="section"
        className="panel page-section settings-card"
        aria-labelledby="interface-sidebar-heading"
      >
        <h3 id="interface-sidebar-heading">Sidebar</h3>
        <SettingRow
          label={INTERFACE_LABEL.railHover}
          hint="Liquid: the item flows out of the rail with its name. Icons only: the icon turns bold."
          error={errorOf('railHover')}
        >
          {(control) => (
            <Segmented
              {...control}
              aria-labelledby={labelIdOf(control.id)}
              disabled={!ready}
              label={INTERFACE_LABEL.railHover}
              value={settings.railHover}
              options={RAIL_HOVERS}
              onChange={(railHover) => {
                save({ railHover });
              }}
            />
          )}
        </SettingRow>
      </Panel>
    </>
  );
}
