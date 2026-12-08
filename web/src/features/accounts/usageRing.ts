// What the rings of an account's usage share, on the accounts page and in the sidebar dock.

// The first two letters of the words of the name: "Private Max" gives PM, "support" gives SU.
export function initials(name: string): string {
  const words = (name.split('@')[0] ?? '').match(/[\p{L}\p{N}]+/gu) ?? [];
  const letters =
    words.length > 1
      ? words.slice(0, 2).map((word) => Array.from(word)[0])
      : Array.from(words[0] ?? '').slice(0, 2);
  return letters.join('').toLocaleUpperCase();
}

export function resetTime(resetsAt: number | null | undefined): string | null {
  if (resetsAt === null || resetsAt === undefined) return null;
  return new Date(resetsAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

// A window is over its limit from the limit on; without a limit it never is.
export function reachedLimit(percent: number, limit: number | null | undefined): boolean {
  return limit != null && percent >= limit;
}
