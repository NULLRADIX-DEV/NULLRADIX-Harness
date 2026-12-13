// Days a "Review in 90 days" puts the next review date ahead.
export const REVIEW_DAYS = 90;

const DAY_MS = 24 * 60 * 60 * 1000;

export function reviewIn(days: number, now: number): number {
  return now + days * DAY_MS;
}

// Where an entry opens in the entries view: its project area, its id.
export function entryLink(id: string, projectKey: string | null | undefined): string {
  const params = new URLSearchParams();
  if (projectKey != null && projectKey !== '') params.set('project', projectKey);
  params.set('entry', id);
  return `/memory?${params.toString()}`;
}

// "1 group", "3 groups"
export function plural(count: number, one: string, many: string): string {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}
