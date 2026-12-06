export const POPOVER_CLASS = 'popover-surface';

// Whether an event came from inside a popover, which sits outside the panel it opened from.
export function inPopover(event: Event): boolean {
  return event
    .composedPath()
    .some((node) => node instanceof Element && node.classList.contains(POPOVER_CLASS));
}
