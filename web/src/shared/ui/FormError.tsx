import type { ProblemFix } from '../api/problemFixes';
import { LinkButton } from './LinkButton';

// The message of a failed action; a known problem also gets the button to its fix.
export function FormError({
  message,
  fix,
}: {
  message: string | null;
  fix?: ProblemFix | null | undefined;
}) {
  if (!message) return null;
  if (!fix) {
    return (
      <p className="form-error" role="alert">
        {message}
      </p>
    );
  }
  return (
    <div className="form-error-fix">
      <p className="form-error" role="alert">
        {message}
      </p>
      <LinkButton className="small" to={fix.to}>
        {fix.label}
      </LinkButton>
    </div>
  );
}

// The message of one field, shown under it and named by the field's aria-describedby.
export function FieldError({ id, message }: { id: string; message: string | undefined }) {
  if (!message) return null;
  return (
    <p id={id} className="form-error field-error">
      {message}
    </p>
  );
}
