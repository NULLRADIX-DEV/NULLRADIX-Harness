import { createPortal } from 'react-dom';
import { useSection } from './sectionContext';

export type SaveState = 'idle' | 'dirty' | 'saving' | 'saved' | 'error';

const TEXT: Record<SaveState, string> = {
  idle: 'Nothing to save',
  dirty: 'Not saved yet',
  saving: 'Saving...',
  saved: 'Saved',
  error: 'Not saved',
};

// The save state of a section, shown in the page header.
export function SaveStatus({ state }: { state: SaveState }) {
  const { slot } = useSection();
  if (!slot) return null;
  return createPortal(
    <p className={`save-status ${state}`} role="status">
      {state === 'saved' && (
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M5 12.5l4.5 4.5L19 7.5" />
        </svg>
      )}
      {TEXT[state]}
    </p>,
    slot,
  );
}
