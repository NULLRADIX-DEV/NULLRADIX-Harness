import type { HostAttributes } from '../../shared/ui/SlotHost';

// A section of the done column; its head is the button that folds it.
export function DoneSectionHead({
  title,
  count,
  folded,
  fixed,
  onSwitch,
  ...host
}: {
  title: string;
  count: number;
  folded: boolean;
  // a board filter holds every section open
  fixed: boolean;
  onSwitch: () => void;
} & Omit<HostAttributes, 'as'>) {
  return (
    <section {...host} className="db-done-head">
      <button
        type="button"
        className="db-done-head-button"
        aria-expanded={!folded}
        aria-disabled={fixed || undefined}
        aria-label={`${title} (${String(count)})`}
        onClick={fixed ? undefined : onSwitch}
      >
        <span className="db-done-head-caret" aria-hidden="true" />
        <span className="db-done-head-title">{title}</span>
        <span className="db-done-head-count">{count}</span>
      </button>
    </section>
  );
}
