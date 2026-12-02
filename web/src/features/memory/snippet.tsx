// The daemon marks a search hit from U+0002 to U+0003.
const HIT_START = '\u0002';
const HIT_END = '\u0003';

export interface SnippetPart {
  text: string;
  hit: boolean;
}

export function snippetParts(snippet: string): SnippetPart[] {
  const parts: SnippetPart[] = [];
  let hit = false;
  let text = '';
  function flush() {
    if (text !== '') parts.push({ text, hit });
    text = '';
  }
  for (const char of snippet) {
    if (char === HIT_START || char === HIT_END) {
      flush();
      hit = char === HIT_START;
    } else {
      text += char;
    }
  }
  flush();
  return parts;
}

// Text with its hits as mark elements, never as HTML.
export function Snippet({ text }: { text: string }) {
  return (
    <>
      {snippetParts(text).map((part, index) =>
        part.hit ? <mark key={index}>{part.text}</mark> : <span key={index}>{part.text}</span>,
      )}
    </>
  );
}
