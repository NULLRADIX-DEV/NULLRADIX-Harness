import { useState } from 'react';
import { useNavigate } from 'react-router';
import { NEW_PARAM } from '../board/BoardPage';
import { sidebarShortcutLabel } from '../../app/layout/sidebar';
import { ShortcutHelp } from './ShortcutHelp';
import { shortcutLabel } from './shortcut';
import { useShortcut, useShortcutListener } from './shortcuts';

const GO_TO = [
  ['b', 'Board', '/board'],
  ['i', 'Inbox', '/inbox'],
  ['d', 'Dashboard', '/dashboard'],
  ['q', 'Questions', '/questions'],
  ['m', 'Memory', '/memory'],
  ['s', 'Sessions', '/sessions'],
  [',', 'Settings', '/settings'],
] as const;

function GoTo({ keyName, label, path }: { keyName: string; label: string; path: string }) {
  const navigate = useNavigate();
  useShortcut({
    keys: `g ${keyName}`,
    label,
    group: 'Go to',
    run: () => {
      void navigate(path);
    },
  });
  return null;
}

// The keys of every page; the page-specific ones register where they act.
export function GlobalShortcuts() {
  const navigate = useNavigate();
  const [helping, setHelping] = useState(false);
  useShortcutListener();
  useShortcut({
    keys: 'c',
    label: 'New ticket',
    group: 'General',
    run: () => {
      void navigate(`/board?${NEW_PARAM}=1`);
    },
  });
  useShortcut({
    keys: '?',
    label: 'Keyboard shortcuts',
    group: 'General',
    run: () => {
      setHelping(true);
    },
  });
  useShortcut({
    keys: '',
    label: 'Search and commands, also in a field',
    group: 'General',
    shown: shortcutLabel().split(' '),
  });
  useShortcut({
    keys: '',
    label: 'Toggle the sidebar',
    group: 'General',
    shown: sidebarShortcutLabel().split('+'),
  });
  return (
    <>
      {GO_TO.map(([keyName, label, path]) => (
        <GoTo key={keyName} keyName={keyName} label={label} path={path} />
      ))}
      {helping && (
        <ShortcutHelp
          onClose={() => {
            setHelping(false);
          }}
        />
      )}
    </>
  );
}
