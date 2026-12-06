// The node a search means: whole text, then end after a separator, then start, then any part.
export function findNode(
  keys: readonly string[],
  texts: readonly string[],
  query: string,
  separators: readonly string[],
): string | null {
  const asked = query.trim().toLowerCase();
  if (asked === '') return null;
  const lower = texts.map((text) => text.toLowerCase());
  const at = (match: (text: string) => boolean) => {
    const index = lower.findIndex(match);
    return index < 0 ? null : (keys[index] ?? null);
  };
  return (
    at((text) => text === asked) ??
    at((text) => separators.some((separator) => text.endsWith(`${separator}${asked}`))) ??
    at((text) => text.startsWith(asked)) ??
    at((text) => text.includes(asked)) ??
    null
  );
}
