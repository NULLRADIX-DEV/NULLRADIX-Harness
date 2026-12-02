import { useId } from 'react';
import { Dialog } from '../../shared/ui/Dialog';
import { IconButton } from '../../shared/ui/IconButton';
import { GROUP_ORDER, useShortcutList, type Shortcut } from './shortcuts';
import './shortcuts.css';

function Caps({ shortcut }: { shortcut: Shortcut }) {
  return (
    <span className="shortcut-caps">
      {shortcut.caps.map((cap, at) => (
        <span key={at} className="shortcut-cap">
          {shortcut.sequence && at > 0 && <span className="shortcut-then">then</span>}
          <kbd>{cap}</kbd>
        </span>
      ))}
    </span>
  );
}

// Every registered shortcut by group.
export function ShortcutHelp({ onClose }: { onClose: () => void }) {
  const id = useId();
  const list = useShortcutList();
  const groups = GROUP_ORDER.map((group) => ({
    group,
    items: list.filter((shortcut) => shortcut.group === group),
  })).filter(({ items }) => items.length > 0);
  return (
    <Dialog
      labelledBy={`${id}-title`}
      className="panel db-modal shortcut-help"
      size="md"
      onEscape={onClose}
      onSubmit={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <div className="shortcut-head">
        <h2 id={`${id}-title`}>Keyboard shortcuts</h2>
        <IconButton icon="close" label="Close" variant="ghost" type="button" onClick={onClose} />
      </div>
      <div className="shortcut-groups">
        {groups.map(({ group, items }) => (
          <section key={group} className="shortcut-group" aria-label={group}>
            <h3>{group}</h3>
            <dl>
              {items.map((shortcut) => (
                <div key={shortcut.id} className="shortcut-row">
                  <dt>{shortcut.label}</dt>
                  <dd>
                    <Caps shortcut={shortcut} />
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  );
}
