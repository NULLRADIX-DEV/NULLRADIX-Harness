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
import { randomId } from '../../shared/lib/randomId';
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

// Where a drop lands in the text; browsers without the call use the caret.
function dropOffset(box: HTMLTextAreaElement, x: number, y: number): number {
  const finder = (document as { caretPositionFromPoint?: Document['caretPositionFromPoint'] })
    .caretPositionFromPoint;
  const position = finder?.call(document, x, y);
  return position?.offsetNode === box ? position.offset : box.selectionStart;
}

// Image text without brackets; a bracket ends the alt text of the Markdown image early.
function altText(file: File): string {
  return file.name.replace(/[[\]]/g, '');
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

// A Markdown text box with a live preview, ticket suggestions after `#` and pasted images.
export function MarkdownEditor({
  value,
  onChange,
  label,
  rows = 12,
  placeholder,
  autoFocus = false,
  tickets = [],
  onKeyDown,
  kind = 'markdown',
  diagramTitle,
  showPreview = true,
  images = true,
  readOnly = false,
  onUploadsChange,
}: {
  value: string;
  onChange: (value: string) => void;
  label: string;
  rows?: number;
  placeholder?: string;
  autoFocus?: boolean;
  tickets?: readonly TicketChoice[];
  // runs for every key the suggestion list does not take
  onKeyDown?: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  kind?: 'markdown' | 'diagram';
  diagramTitle?: string | undefined;
  showPreview?: boolean;
  // false for text that is saved outside the app: no image is uploaded
  images?: boolean;
  readOnly?: boolean;
  // the number of images still uploading; their placeholders must not be saved
  onUploadsChange?: (pending: number) => void;
}) {
  const box = useRef<HTMLTextAreaElement>(null);
  const latest = useRef(value);
  const caret = useRef<number | null>(null);
  const [suggesting, setSuggesting] = useState<Suggesting | null>(null);
  const [problems, setProblems] = useState<readonly string[]>([]);
  const [pending, setPending] = useState(0);
  const listId = useId();
  const preview = useSettled(value);

  useLayoutEffect(() => {
    latest.current = value;
  }, [value]);

  useEffect(() => {
    onUploadsChange?.(pending);
  }, [pending, onUploadsChange]);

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

  async function upload(file: File, marker: string) {
    try {
      const url = await uploadImage(file);
      const link = `![${altText(file) || 'image'}](${url})`;
      // a function as replacement: `$&` or `$'` in a file name stay text
      change(latest.current.replace(marker, () => link));
    } catch (error) {
      change(latest.current.replace(marker, () => ''));
      setProblems((before) => [...before, `The image could not be stored: ${message(error)}`]);
    } finally {
      setPending((before) => before - 1);
    }
  }

  // Each image gets a placeholder of its own; typing or another upload never moves it.
  function insert(files: File[], text: string, from: number, to: number) {
    const refused: string[] = [];
    const accepted = files.filter((file) => {
      const name = file.name || 'The image';
      if (!IMAGE_TYPES.includes(file.type)) refused.push(`${name} is no PNG, JPEG or WebP image.`);
      else if (file.size > IMAGE_MAX_BYTES) refused.push(`${name} is larger than 5 MiB.`);
      else return true;
      return false;
    });
    setProblems(refused);
    const markers = accepted.map(
      (file) => `![Uploading ${altText(file)}...](upload:${randomId()})`,
    );
    const added = text + markers.join('');
    const current = latest.current;
    change(current.slice(0, from) + added + current.slice(to), from + added.length);
    setPending((before) => before + accepted.length);
    accepted.forEach((file, index) => {
      void upload(file, markers[index] ?? '');
    });
  }

  function onPaste(event: ClipboardEvent<HTMLTextAreaElement>) {
    if (kind !== 'markdown' || !images) return;
    const files = imageFiles(event.clipboardData);
    if (files.length === 0) return;
    event.preventDefault();
    const target = event.currentTarget;
    // text copied together with the image stays
    insert(
      files,
      event.clipboardData.getData('text/plain'),
      target.selectionStart,
      target.selectionEnd,
    );
  }

  function onDrop(event: DragEvent<HTMLTextAreaElement>) {
    if (kind !== 'markdown') return;
    const files = imageFiles(event.dataTransfer);
    if (files.length === 0) return;
    // the browser would open the file in place of the page
    event.preventDefault();
    if (!images) return;
    const at = dropOffset(event.currentTarget, event.clientX, event.clientY);
    insert(files, '', at, at);
  }

  const optionId = (index: number) => `${listId}-${String(index)}`;

  return (
    <div className="md-editor">
      <div className="md-editor-write">
        <textarea
          ref={box}
          aria-label={label}
          rows={rows}
          spellCheck={false}
          placeholder={placeholder}
          value={value}
          readOnly={readOnly}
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
        <FormError message={problems.length === 0 ? null : problems.join(' ')} />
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
