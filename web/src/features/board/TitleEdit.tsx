import { useEffect, useRef, useState, type KeyboardEvent } from 'react';

// One-line title field: Enter and leaving save a changed title, Escape keeps the old one.
export function TitleEdit({
  id,
  cardKey,
  title,
  onSave,
  onDone,
}: {
  id: string;
  cardKey: string;
  title: string;
  onSave: (title: string) => Promise<boolean>;
  // `refocus` is set when the keyboard ended the edit
  onDone: (refocus: boolean) => void;
}) {
  const [draft, setDraft] = useState(title);
  const [saving, setSaving] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const finished = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    input.current?.select();
    return () => {
      mounted.current = false;
    };
  }, []);

  async function finish(save: boolean, refocus: boolean) {
    if (finished.current) return;
    finished.current = true;
    const next = draft.trim();
    if (save && next !== '' && next !== title) {
      setSaving(true);
      await onSave(next);
    }
    if (mounted.current) onDone(refocus);
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    event.stopPropagation();
    if (event.nativeEvent.isComposing) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      void finish(true, true);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      void finish(false, true);
    }
  }

  return (
    <input
      ref={input}
      id={id}
      className="card-title-input"
      aria-label={`Title of ${cardKey}`}
      value={draft}
      readOnly={saving}
      autoFocus
      autoComplete="off"
      onChange={(event) => {
        setDraft(event.target.value);
      }}
      onKeyDown={onKeyDown}
      onBlur={() => {
        void finish(true, false);
      }}
    />
  );
}
