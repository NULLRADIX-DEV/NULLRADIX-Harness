import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type KeyboardEvent,
  type SyntheticEvent,
} from 'react';
import { FormError } from '../../shared/ui/FormError';
import { MarkdownView } from './MarkdownView';
import { MermaidBlock } from './MermaidBlock';
import { IMAGE_MAX_BYTES, IMAGE_TYPES, imageFiles, uploadImage } from './images';
import { refBefore, suggestTickets, type RefQuery, type TicketChoice } from './ticketRefs';

// The preview follows the text after a short pause; no diagram is redrawn per key.
const PREVIEW_DELAY_MS = 250;

function useSettled(value: string): string {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => {
      setSettled(value);
    }, PREVIEW_DELAY_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [value]);
  return settled;
}

interface Suggesting extends RefQuery {
  active: number;
}

let uploads = 0;

// A Markdown text box with a live preview, ticket suggestions after `#` and pasted images.
export function MarkdownEditor({
  value,
  onChange,
  label,
  id,
  rows = 12,
  placeholder,
  autoFocus = false,
  tickets = [],
  onKeyDown,
  kind = 'markdown',
  diagramTitle,
  showPreview = true,
}: {
  value: string;
  onChange: (value: string) => void;
  label: string;
  id?: string;
  rows?: number;
  placeholder?: string;
  autoFocus?: boolean;
  tickets?: readonly TicketChoice[];
  // runs for every key the suggestion list does not take
  onKeyDown?: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  kind?: 'markdown' | 'diagram';
  diagramTitle?: string | undefined;
  showPreview?: boolean;
}) {
  const box = useRef<HTMLTextAreaElement>(null);
  const latest = useRef(value);
  const caret = useRef<number | null>(null);
  const [suggesting, setSuggesting] = useState<Suggesting | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const listId = useId();
  const preview = useSettled(value);

  useLayoutEffect(() => {
    latest.current = value;
  }, [value]);

  const choices = suggesting === null ? [] : suggestTickets(tickets, suggesting.query);
  const open = choices.length > 0;
  const active = suggesting === null ? 0 : Math.min(suggesting.active, choices.length - 1);

  useLayoutEffect(() => {
    if (caret.current === null || !box.current) return;
    box.current.setSelectionRange(caret.current, caret.current);
    caret.current = null;
  });

  function change(next: string, at?: number) {
    if (at !== undefined) caret.current = at;
    latest.current = next;
    onChange(next);
  }

  function follow(event: SyntheticEvent<HTMLTextAreaElement>) {
    const target = event.currentTarget;
    if (kind !== 'markdown' || target.selectionStart !== target.selectionEnd) {
      setSuggesting(null);
      return;
    }
    const found = refBefore(target.value, target.selectionStart);
    if (found === null || found.query === '') setSuggesting(null);
    else
      setSuggesting((before) => ({
        ...found,
        active: before?.start === found.start ? before.active : 0,
      }));
  }

  function accept(choice: TicketChoice) {
    if (!suggesting || !box.current) return;
    const end = suggesting.start + 1 + suggesting.query.length;
    const text = `#${choice.key} `;
    change(
      value.slice(0, suggesting.start) + text + value.slice(end),
      suggesting.start + text.length,
    );
    setSuggesting(null);
  }

  function keyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (open && suggesting) {
      const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0;
      if (step !== 0) {
        event.preventDefault();
        setSuggesting({ ...suggesting, active: (active + step + choices.length) % choices.length });
        return;
      }
      const choice = choices[active];
      if (
        (event.key === 'Enter' || event.key === 'Tab') &&
        choice &&
        !event.ctrlKey &&
        !event.metaKey
      ) {
        event.preventDefault();
        accept(choice);
        return;
      }
      if (event.key === 'Escape') {
        // closes the list only, never the editor or the panel
        event.preventDefault();
        event.stopPropagation();
        setSuggesting(null);
        return;
      }
    }
    onKeyDown?.(event);
  }

  async function addImages(files: File[], at: number) {
    setProblem(null);
    let insertAt = at;
    for (const file of files) {
      if (!IMAGE_TYPES.includes(file.type)) {
        setProblem(`${file.name || 'The image'} is no PNG, JPEG or WebP image.`);
        continue;
      }
      if (file.size > IMAGE_MAX_BYTES) {
        setProblem(`${file.name || 'The image'} is larger than 5 MiB.`);
        continue;
      }
      uploads += 1;
      const token = `![Uploading image ${String(uploads)}...]()`;
      const text = latest.current;
      change(text.slice(0, insertAt) + token + text.slice(insertAt), insertAt + token.length);
      insertAt += token.length;
      try {
        const url = await uploadImage(file);
        const link = `![${file.name.replace(/[[\]]/g, '') || 'image'}](${url})`;
        change(latest.current.replace(token, link));
      } catch (error) {
        change(latest.current.replace(token, ''));
        setProblem(
          `The image could not be stored: ${error instanceof Error ? error.message : String(error)}`,
        );
      }
    }
  }

  function onPaste(event: ClipboardEvent<HTMLTextAreaElement>) {
    if (kind !== 'markdown') return;
    const files = imageFiles(event.clipboardData);
    if (files.length === 0) return;
    event.preventDefault();
    const target = event.currentTarget;
    const text = target.value;
    const start = target.selectionStart;
    // the pasted image replaces the selected text
    if (target.selectionEnd > start)
      change(text.slice(0, start) + text.slice(target.selectionEnd), start);
    void addImages(files, start);
  }

  function onDrop(event: DragEvent<HTMLTextAreaElement>) {
    if (kind !== 'markdown') return;
    const files = imageFiles(event.dataTransfer);
    if (files.length === 0) return;
    event.preventDefault();
    void addImages(files, event.currentTarget.selectionStart);
  }

  const optionId = (index: number) => `${listId}-${String(index)}`;

  return (
    <div className="md-editor">
      <div className="md-editor-write">
        <textarea
          ref={box}
          id={id}
          aria-label={label}
          rows={rows}
          spellCheck={false}
          placeholder={placeholder}
          value={value}
          autoFocus={autoFocus}
          aria-autocomplete={kind === 'markdown' ? 'list' : undefined}
          aria-controls={open ? listId : undefined}
          aria-activedescendant={open ? optionId(active) : undefined}
          onChange={(event) => {
            change(event.target.value);
            follow(event);
          }}
          onSelect={follow}
          onBlur={() => {
            setSuggesting(null);
          }}
          onKeyDown={keyDown}
          onPaste={onPaste}
          onDrop={onDrop}
        />
        {open && (
          <ul id={listId} role="listbox" aria-label="Tickets" className="md-suggest">
            {choices.map((choice, index) => (
              <li
                key={choice.key}
                id={optionId(index)}
                role="option"
                aria-selected={index === active}
                className={index === active ? 'active' : undefined}
                onMouseDown={(event) => {
                  // keeps the focus in the text box
                  event.preventDefault();
                  accept(choice);
                }}
              >
                <span className="mono">{choice.key}</span> {choice.title}
              </li>
            ))}
          </ul>
        )}
        <FormError message={problem} />
      </div>
      {showPreview && (
        <section className="md-editor-preview" aria-label="Preview">
          {preview.trim() === '' ? (
            <p className="muted">Nothing to preview.</p>
          ) : kind === 'diagram' ? (
            <MermaidBlock source={preview} title={diagramTitle} />
          ) : (
            <MarkdownView source={preview} diagramTitle={diagramTitle} />
          )}
        </section>
      )}
    </div>
  );
}
