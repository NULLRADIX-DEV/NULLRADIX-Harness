import { ApiProblemError } from './errors';

// The first message per field of a problem; empty for other errors.
export function fieldErrors(error: unknown): Readonly<Record<string, string>> {
  const found: Record<string, string> = {};
  if (error instanceof ApiProblemError) {
    for (const issue of error.fields) found[issue.field] ??= issue.message;
  }
  return found;
}

// Whether the error has anything the form cannot show under one of `shown`.
export function hasUnplacedProblem(error: unknown, shown: readonly string[]): boolean {
  if (!(error instanceof ApiProblemError)) return error != null;
  const fields = Object.keys(fieldErrors(error));
  return fields.length === 0 || fields.some((field) => !shown.includes(field));
}
