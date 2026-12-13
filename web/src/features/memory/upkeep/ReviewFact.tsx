import { useState } from 'react';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { FormError } from '../../../shared/ui/FormError';
import { memoryProblem } from '../messages';
import type { Memory } from '../queries';
import { useReviewMemory } from './queries';
import { REVIEW_DAYS, reviewIn } from './upkeep';
import './upkeep.css';

const DAY = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });

// The review date of an entry: when a person looks at it again, and the buttons that move it.
export function ReviewFact({ memory }: { memory: Memory }) {
  const review = useReviewMemory();
  const [problem, setProblem] = useState<string | null>(null);
  const reviewAt = memory.reviewAt ?? null;
  const [now] = useState(() => Date.now());
  const stale = reviewAt !== null && reviewAt <= now;

  function set(next?: number) {
    setProblem(null);
    const base = { id: memory.id, version: memory.version };
    review.mutate(next === undefined ? base : { ...base, reviewAt: next }, {
      onError: (error) => {
        setProblem(memoryProblem(error, 'Could not update the review date.'));
      },
    });
  }

  return (
    <>
      <dt>Review</dt>
      <dd>
        <span className="mem-review">
          {reviewAt === null ? (
            <span>No review date</span>
          ) : stale ? (
            <>
              <Badge tone="waiting">Stale</Badge>
              <span>since {DAY.format(reviewAt)}; out of the compact index</span>
            </>
          ) : (
            <span>on {DAY.format(reviewAt)}</span>
          )}
          {reviewAt !== null && (
            <Button
              type="button"
              disabled={review.isPending}
              onClick={() => {
                set();
              }}
            >
              {stale ? 'Reviewed' : 'Clear'}
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            disabled={review.isPending}
            onClick={() => {
              set(reviewIn(REVIEW_DAYS, Date.now()));
            }}
          >
            {reviewAt === null
              ? `Review in ${String(REVIEW_DAYS)} days`
              : `In ${String(REVIEW_DAYS)} days`}
          </Button>
        </span>
        <FormError message={problem} />
      </dd>
    </>
  );
}
