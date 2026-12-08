import { ApiProblemError } from '../../shared/api/errors';
import { Button } from '../../shared/ui/Button';
import { CONFLICT_MESSAGE } from './labels';

export function isConflict(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'version-conflict';
}

// A save met a newer list: nothing is retried until the person loads it.
export function ConflictNotice({ onLoad }: { onLoad: () => void }) {
  return (
    <div className="form-error" role="alert">
      <p>{CONFLICT_MESSAGE}</p>
      <Button type="button" className="small" onClick={onLoad}>
        Load current
      </Button>
    </div>
  );
}
